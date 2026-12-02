//! Decision and control files across the compile boundary, end to end: the real compiler
//! over a working copy into a fresh database, promoting (ruling R32, final review I5).
//!
//! A `*.decision.yml` (or its paired `*.control.yml`) that does not compile is reported per
//! file and leaves the revision `ready` and promoted; a `*.control.yml` with no decision of
//! its stem beside it is not compiled at all, so another format's file of that suffix
//! cannot stop a workspace's promotion.
//!
//! Database-backed through [`common::fresh_db`] — own database per test (`db-per-test`).

use std::path::Path;

use entity::workspaces::WorkspaceStatus;
use entity::{
    decision_control_schemas, decision_definitions, organizations, revisions, workspaces,
};
use oxy_compile::{CompileOutcome, Promotion, RevisionStatus};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
};
use uuid::Uuid;

use crate::common::Schema;

async fn setup_db() -> DatabaseConnection {
    let (db, test_url) = crate::common::fresh_db(Schema::Central).await;
    // SAFETY: single-threaded test setup before any other env access; nextest runs each
    // test in its own process.
    unsafe {
        std::env::set_var("OXY_DATABASE_URL", &test_url);
        std::env::remove_var("OXY_DATABASE_AUTH_MODE");
    }
    db
}

fn write(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

async fn seed_workspace_at(db: &DatabaseConnection, root: &Path) -> Uuid {
    let now = chrono::Utc::now().fixed_offset();
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(org_id),
        name: ActiveValue::Set("decision-compile-org".into()),
        slug: ActiveValue::Set(format!("dc-{}", org_id.simple())),
        logo: ActiveValue::NotSet,
        logo_content_type: ActiveValue::NotSet,
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
    }
    .insert(db)
    .await
    .expect("seed org");
    let ws_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: ActiveValue::Set(ws_id),
        name: ActiveValue::Set("decision-compile-ws".into()),
        org_id: ActiveValue::Set(Some(org_id)),
        path: ActiveValue::Set(Some(root.to_string_lossy().into_owned())),
        status: ActiveValue::Set(WorkspaceStatus::Ready),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    ws_id
}

const GOOD: &str = "name: good
module: good.decision.ts
entities: { topic: skus, key: sku }
horizon: { step: day, length: 4 }
scenarios: 1
seed: 7
inputs:
  demand: { source: custom }
state:
  stock: number
policies:
  - export: restockPolicy
parameters:
  schema: good.control.yml
outputs: [sold, unmet]
metrics:
  lost: { sum: unmet }
goal: { minimize: p50(lost) }
search: { method: grid, budget: 4, top_k: 1 }
";

const GOOD_CONTROL: &str = "parameters:
  ship_qty: { type: int, min: 0, max: 8, default: 0 }
";

async fn compile(db: &DatabaseConnection, ws_id: Uuid, root: &Path) -> CompileOutcome {
    oxy_compile::compile_workspace(oxy_compile::CompileRequest {
        db,
        workspace_id: ws_id,
        workspace_path: root,
        git_sha: None,
        branch: Some("main".to_string()),
        compiler_version: oxy_compile::compiler_version(),
        promote: true,
        kind: oxy_compile::RevisionKind::Main,
        owner_user_id: None,
        config_gate: Some(oxy_compile_runtime::config_gate::runtime_config_gate(
            oxy_feature_flags::port(),
        )),
    })
    .await
    .expect("compile the workspace")
}

fn working_copy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("workspace dir");
    let root = dir.path();
    write(root, "config.yml", "models: []\ndatabases: []\n");
    write(root, "decisions/good.decision.yml", GOOD);
    write(root, "decisions/good.control.yml", GOOD_CONTROL);
    write(root, "decisions/bad.decision.yml", "name: [not, a, name]\n");
    // The world-model controls format: no decision of this stem, so not a control schema.
    write(
        root,
        "world/replenishment.control.yml",
        "name: replenishment\nkind: acting\n",
    );
    dir
}

#[tokio::test]
async fn a_bad_decision_file_does_not_block_a_good_one() {
    let db = setup_db().await;
    let files = working_copy();
    let ws_id = seed_workspace_at(&db, files.path()).await;
    let outcome = compile(&db, ws_id, files.path()).await;

    assert_eq!(
        outcome.status,
        RevisionStatus::Ready,
        "{:?}",
        outcome.failures
    );
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.promotion, Promotion::Promoted);
    let reported: Vec<&str> = outcome.problems.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        reported,
        ["decisions/bad.decision.yml"],
        "the bad one is reported"
    );

    let decisions: Vec<String> = decision_definitions::Entity::find()
        .filter(decision_definitions::Column::RevisionId.eq(outcome.revision_id))
        .all(&db)
        .await
        .expect("read decisions")
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(
        decisions,
        ["good"],
        "the good decision compiles; the bad has no row"
    );

    let controls: Vec<String> = decision_control_schemas::Entity::find()
        .filter(decision_control_schemas::Column::RevisionId.eq(outcome.revision_id))
        .all(&db)
        .await
        .expect("read control schemas")
        .into_iter()
        .map(|c| c.file_path)
        .collect();
    assert_eq!(
        controls,
        ["decisions/good.control.yml"],
        "an unpaired control file is not compiled"
    );

    let revision = revisions::Entity::find_by_id(outcome.revision_id)
        .one(&db)
        .await
        .expect("read the revision")
        .expect("the revision exists");
    assert_eq!(revision.status, "ready");
    let summary = revision.error_summary.expect("the problem is recorded");
    assert_eq!(
        summary["problems"][0]["path"], "decisions/bad.decision.yml",
        "{summary}"
    );
    assert!(summary.get("failures").is_none(), "{summary}");
}
