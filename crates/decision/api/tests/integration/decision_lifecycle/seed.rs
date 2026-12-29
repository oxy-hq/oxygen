//! A workspace with a compiled restock decision, its decision builds (production and staging
//! each pointing at a build of their own), and the custom app whose builds list it in their
//! `oxy-app.json` `decisions` block.

use chrono::Utc;
use entity::{
    app_builds, apps, decision_builds, decision_definitions, decision_environments, organizations,
    revisions, workspaces,
};
use oxy_api_decision::decision::store::{self, NewRun};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseBackend, DatabaseConnection,
    Statement,
};
use serde_json::{Value, json};
use uuid::Uuid;

pub const APP: &str = "restock-app";
pub const DECISION: &str = "restock";
/// The sha256 the compiled file and both decision builds record.
pub const FILE_SHA: &str = "4f5c9a1e0b7d3c2a8e6f1d0c9b8a7f6e5d4c3b2a1f0e9d8c7b6a5f4e3d2c1b0a";
/// The levers the app's manifest claims.
pub const LEVERS: [&str; 1] = ["ship_qty"];

#[derive(Clone)]
pub struct World {
    pub org: Uuid,
    pub workspace: Uuid,
    pub revision: Uuid,
    pub app: Uuid,
    /// The decision builds each environment serves (`decision_builds.build_id`).
    pub production_build: String,
    pub staging_build: String,
}

/// The decision file as compiled (`decision_definitions.definition`).
pub fn definition() -> Value {
    json!({
        "name": DECISION,
        "module": "restock.decision.ts",
        "entities": { "topic": "skus", "key": "sku" },
        "horizon": { "step": "day", "length": 4 },
        "scenarios": 4,
        "seed": 7,
        "inputs": { "demand": { "source": "custom" } },
        "state": { "stock": "number" },
        "policies": [{ "export": "restockPolicy" }],
        "parameters": { "ship_qty": { "type": "int", "min": 0, "max": 8, "default": 0 } },
        "outputs": ["sold", "unmet"],
        "metrics": { "lost": { "sum": "unmet" } },
        "goal": { "minimize": "p50(lost)" },
        "search": { "method": "grid", "budget": 20, "top_k": 2 },
    })
}

/// The app's manifest: it lists the decision and owns [`LEVERS`].
pub fn manifest() -> Value {
    json!({
        "schemaVersion": 2,
        "slug": APP,
        "decisions": { DECISION: { "levers": LEVERS } },
    })
}

async fn build(db: &DatabaseConnection, app: Uuid, name: &str) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let build_id = format!("{name}-{}", id.simple());
    app_builds::ActiveModel {
        id: Set(id),
        app_id: Set(app),
        build_id: Set(build_id.clone()),
        s3_prefix: Set(format!("apps/{build_id}")),
        created_at: Set(Utc::now().fixed_offset()),
        validation_status: Set("ok".into()),
        manifest_json: Set(Some(manifest())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed build");
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO app_environments (app_id, name, kind, build_id) VALUES ($1, $2, $2, $3)",
        [app.into(), name.into(), id.into()],
    ))
    .await
    .expect("seed environment");
    (id, build_id)
}

/// A decision build of `decision` that `environment` serves.
pub async fn decision_build(
    db: &DatabaseConnection,
    workspace: Uuid,
    decision: &str,
    environment: &str,
    file_sha: &str,
) -> String {
    let id = Uuid::new_v4();
    let build_id = format!("{environment}-{}", id.simple());
    decision_builds::ActiveModel {
        id: Set(id),
        workspace_id: Set(workspace),
        decision_name: Set(decision.into()),
        build_id: Set(build_id.clone()),
        module_sha256: Set("0".repeat(64)),
        file_sha256: Set(file_sha.into()),
        commit_sha: Set(None),
        published_by: Set(None),
        created_at: Set(Utc::now().fixed_offset()),
    }
    .insert(db)
    .await
    .expect("seed decision build");
    decision_environments::ActiveModel {
        workspace_id: Set(workspace),
        decision_name: Set(decision.into()),
        name: Set(environment.into()),
        build_id: Set(id),
        updated_by: Set(None),
        updated_at: Set(Utc::now().fixed_offset()),
    }
    .insert(db)
    .await
    .expect("seed decision environment");
    build_id
}

/// A workspace that is not `w`'s: an org holds one workspace (`uq_workspaces_org_id`), so
/// it is the only workspace of an org of its own.
pub async fn other_workspace(db: &DatabaseConnection) -> Uuid {
    let now = Utc::now().fixed_offset();
    let org = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org),
        name: Set("other-org".into()),
        slug: Set(format!("other-{}", org.simple())),
        logo: sea_orm::ActiveValue::NotSet,
        logo_content_type: sea_orm::ActiveValue::NotSet,
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .expect("seed the other org");
    let workspace = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(workspace),
        org_id: Set(Some(org)),
        name: Set("other".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed the other workspace");
    workspace
}

pub async fn world(db: &DatabaseConnection) -> World {
    let org = seed_org(db).await;
    let workspace = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(workspace),
        org_id: Set(Some(org)),
        name: Set("decisions".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    let revision = seed_revision(db, workspace).await;
    decision_definitions::ActiveModel {
        revision_id: Set(revision),
        name: Set(DECISION.into()),
        file_path: Set("decisions/restock.decision.yml".into()),
        app_slug: Set(String::new()),
        file_sha256: Set(Some(FILE_SHA.into())),
        definition: Set(definition()),
    }
    .insert(db)
    .await
    .expect("seed decision");
    let app = seed_app(db, org, workspace).await;
    build(db, app, "production").await;
    build(db, app, "staging").await;
    let production_build = decision_build(db, workspace, DECISION, "production", FILE_SHA).await;
    let staging_build = decision_build(db, workspace, DECISION, "staging", FILE_SHA).await;
    World {
        org,
        workspace,
        revision,
        app,
        production_build,
        staging_build,
    }
}

async fn seed_org(db: &DatabaseConnection) -> Uuid {
    let now = Utc::now().fixed_offset();
    let org = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org),
        name: Set("decision-org".into()),
        slug: Set(format!("decision-{}", org.simple())),
        logo: sea_orm::ActiveValue::NotSet,
        logo_content_type: sea_orm::ActiveValue::NotSet,
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .expect("seed org");
    org
}

/// A ready, promoted-shape revision of `workspace`.
async fn seed_revision(db: &DatabaseConnection, workspace: Uuid) -> Uuid {
    let now = Utc::now().fixed_offset();
    let revision = Uuid::new_v4();
    revisions::ActiveModel {
        revision_id: Set(revision),
        workspace_id: Set(workspace),
        git_sha: Set("deadbeef".into()),
        branch: Set(Some("main".into())),
        schema_version: Set(4),
        status: Set("ready".into()),
        kind: Set("full".into()),
        owner_user_id: Set(None),
        compiler_version: Set("test".into()),
        started_at: Set(now),
        finished_at: Set(Some(now)),
        file_count_seen: Set(1),
        file_count_compiled: Set(1),
        file_count_failed: Set(0),
        error_summary: Set(None),
    }
    .insert(db)
    .await
    .expect("seed revision");
    revision
}

async fn seed_app(db: &DatabaseConnection, org: Uuid, workspace: Uuid) -> Uuid {
    let app = Uuid::new_v4();
    apps::ActiveModel {
        id: Set(app),
        org_id: Set(org),
        project_id: Set(workspace),
        slug: Set(APP.into()),
        name: Set("Restock".into()),
        branch: Set("main".into()),
        source_repo: Set("git@example.com:acme/restock.git".into()),
        status: Set("active".into()),
        source_type: Set("s3".into()),
        source_config: Set(json!({})),
        visibility: Set("org".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    app
}

/// A run of the decision as the start route queues it, the hashes empty until the executor
/// pins them.
pub fn new_run(w: &World, mode: &str) -> NewRun {
    NewRun {
        run_id: Uuid::new_v4(),
        workspace_id: w.workspace,
        revision_id: w.revision,
        decision_name: DECISION.into(),
        app_slug: Some(APP.into()),
        environment: Some("production".into()),
        mode: mode.into(),
        seed: 0,
        spec_hash: String::new(),
        control_schema_revision: None,
        module_hash: String::new(),
        initial_state_hash: String::new(),
        current_parameters_hash: String::new(),
        inputs_as_of: json!({}),
        parameter_space: json!({}),
        budgets: json!({}),
        request: json!({}),
    }
}

/// Queue [`new_run`].
pub async fn queue(db: &DatabaseConnection, w: &World, mode: &str) -> Uuid {
    let run = new_run(w, mode);
    let run_id = run.run_id;
    store::queue_run(db, run).await.expect("queue run");
    run_id
}
