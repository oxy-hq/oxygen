//! The call gate over Postgres (`oxy_server::llm_call_gate::PgLlmCallGate`):
//! who made a call decides where its record lives, and nothing is counted
//! twice. An app's call follows the app's pause switch and lands in
//! `app_llm_usage_daily`; a surface's lands in `workspace_llm_usage_daily`;
//! an agent run's lands in neither, because the run's own events record it.

use agentic_core::llm::{LlmCallSource, LlmCallUsage, LlmCaller, LlmRefusal};
use chrono::{TimeZone, Utc};
use entity::{app_llm_usage_daily, apps, organizations, workspace_llm_usage_daily, workspaces};
use oxy_server::llm_call_gate::{PgLlmCallGate, record_at};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder,
};
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

/// An org, its workspace and one app: `(workspace_id, app_id)`.
async fn seed(db: &DatabaseConnection) -> (Uuid, Uuid) {
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org_id),
        name: Set("Gate Org".into()),
        slug: Set(format!("gate-{org_id}")),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(workspace_id),
        name: Set("Gate Workspace".into()),
        org_id: Set(Some(org_id)),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    let app_id = Uuid::new_v4();
    apps::ActiveModel {
        id: Set(app_id),
        slug: Set(format!("gate-{app_id}")),
        name: Set("Gate".into()),
        org_id: Set(org_id),
        project_id: Set(workspace_id),
        branch: Set("main".into()),
        source_repo: Set("gate/test".into()),
        status: Set("active".into()),
        source_type: Set("s3".into()),
        source_config: Set(serde_json::json!({})),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    (workspace_id, app_id)
}

fn app_caller(workspace_id: Uuid, app_id: Uuid) -> LlmCaller {
    LlmCaller {
        workspace_id,
        source: LlmCallSource::AppFunction {
            app_id,
            function_name: "read-bill".into(),
            environment: "production".into(),
        },
    }
}

fn surface_caller(workspace_id: Uuid) -> LlmCaller {
    LlmCaller {
        workspace_id,
        source: LlmCallSource::Surface("world_model_proxy"),
    }
}

fn usage(model: &str, failed: bool, tokens: u64) -> LlmCallUsage {
    LlmCallUsage {
        model: model.into(),
        failed,
        input_tokens: tokens,
        output_tokens: tokens * 2,
        cache_read_tokens: 1,
        cache_write_tokens: 1,
    }
}

async fn surface_rows(
    db: &DatabaseConnection,
    workspace_id: Uuid,
) -> Vec<workspace_llm_usage_daily::Model> {
    workspace_llm_usage_daily::Entity::find()
        .filter(workspace_llm_usage_daily::Column::WorkspaceId.eq(workspace_id))
        .order_by_asc(workspace_llm_usage_daily::Column::Model)
        .order_by_asc(workspace_llm_usage_daily::Column::Day)
        .all(db)
        .await
        .expect("read surface usage")
}

async fn app_rows(db: &DatabaseConnection, app_id: Uuid) -> Vec<app_llm_usage_daily::Model> {
    app_llm_usage_daily::Entity::find()
        .filter(app_llm_usage_daily::Column::AppId.eq(app_id))
        .all(db)
        .await
        .expect("read app usage")
}

async fn every_row_count(db: &DatabaseConnection) -> (u64, u64) {
    let apps = app_llm_usage_daily::Entity::find().count(db).await.unwrap();
    let surfaces = workspace_llm_usage_daily::Entity::find()
        .count(db)
        .await
        .unwrap();
    (apps, surfaces)
}

#[tokio::test]
async fn an_apps_call_follows_its_pause_and_is_recorded_under_the_app_only() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let (workspace_id, app_id) = seed(&db).await;
    let gate = PgLlmCallGate::over(db.clone());
    let caller = app_caller(workspace_id, app_id);

    gate.admit(&caller).await.expect("not paused: admitted");
    gate.record(&caller, &usage("m-a", false, 10))
        .await
        .unwrap();
    let rows = app_rows(&db, app_id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].function_name.as_str(), rows[0].environment.as_str()),
        ("read-bill", "production")
    );
    assert_eq!((rows[0].calls, rows[0].failed_calls), (1, 0));
    assert_eq!((rows[0].input_tokens, rows[0].output_tokens), (10, 20));
    assert!(
        surface_rows(&db, workspace_id).await.is_empty(),
        "an app's call is not also a surface's"
    );

    let mut active: apps::ActiveModel = apps::Entity::find_by_id(app_id)
        .one(&db)
        .await
        .unwrap()
        .unwrap()
        .into();
    active.llm_paused = Set(true);
    active.update(&db).await.unwrap();
    assert_eq!(gate.admit(&caller).await, Err(LlmRefusal::Paused));
    gate.admit(&surface_caller(workspace_id))
        .await
        .expect("the app's pause stops the app, not the workspace's surfaces");
}

#[tokio::test]
async fn a_surfaces_calls_add_up_per_source_model_and_utc_day() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let (workspace_id, app_id) = seed(&db).await;
    let caller = surface_caller(workspace_id);
    let morning = Utc.with_ymd_and_hms(2026, 12, 11, 8, 0, 0).unwrap();
    let evening = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();
    let next_day = Utc.with_ymd_and_hms(2026, 12, 12, 0, 0, 1).unwrap();
    for (usage, at) in [
        (usage("m-a", false, 10), evening),
        (usage("m-a", true, 0), morning),
        (usage("m-b", false, 5), morning),
        (usage("m-a", false, 1), next_day),
    ] {
        record_at(&db, &caller, &usage, at).await.unwrap();
    }

    let rows = surface_rows(&db, workspace_id).await;
    assert_eq!(rows.len(), 3, "m-a on two days, m-b on one: {rows:?}");
    let day_one = &rows[0];
    assert_eq!(day_one.source, "world_model_proxy");
    assert_eq!(day_one.model, "m-a");
    assert_eq!((day_one.calls, day_one.failed_calls), (2, 1));
    assert_eq!((day_one.input_tokens, day_one.output_tokens), (10, 20));
    assert_eq!(
        (day_one.cache_read_tokens, day_one.cache_write_tokens),
        (2, 2),
        "both calls add their cache tokens"
    );
    assert_eq!(
        day_one.last_called_at.with_timezone(&Utc),
        evening,
        "the later call wins, whichever wrote last"
    );
    assert_eq!(
        rows[1].day.to_string(),
        "2026-12-12",
        "UTC midnight starts a new day"
    );
    assert_eq!(rows[2].model, "m-b");
    assert!(
        app_rows(&db, app_id).await.is_empty(),
        "a surface's call is not also an app's"
    );
}

#[tokio::test]
async fn the_gate_records_a_surfaces_call_through_the_port() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let (workspace_id, _) = seed(&db).await;
    let gate = PgLlmCallGate::over(db.clone());
    let caller = surface_caller(workspace_id);
    gate.admit(&caller).await.unwrap();
    gate.record(&caller, &usage("m", false, 3)).await.unwrap();
    gate.record(&caller, &usage("m", true, 0)).await.unwrap();
    let calls: i64 = (surface_rows(&db, workspace_id).await.iter())
        .map(|r| r.calls)
        .sum();
    let failed: i64 = (surface_rows(&db, workspace_id).await.iter())
        .map(|r| r.failed_calls)
        .sum();
    assert_eq!((calls, failed), (2, 1));
}

#[tokio::test]
async fn an_agent_runs_call_is_admitted_and_written_nowhere() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let (workspace_id, _) = seed(&db).await;
    let gate = PgLlmCallGate::over(db.clone());
    let caller = LlmCaller {
        workspace_id,
        source: LlmCallSource::AgentRun,
    };
    gate.admit(&caller).await.unwrap();
    gate.record(&caller, &usage("m", false, 100)).await.unwrap();
    record_at(&db, &caller, &usage("m", false, 100), Utc::now())
        .await
        .unwrap();
    assert_eq!(
        every_row_count(&db).await,
        (0, 0),
        "the run's own events are its record"
    );
}

#[tokio::test]
async fn deleting_the_workspace_deletes_its_surface_rows() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let (workspace_id, app_id) = seed(&db).await;
    let gate = PgLlmCallGate::over(db.clone());
    gate.record(&surface_caller(workspace_id), &usage("m", false, 1))
        .await
        .unwrap();
    apps::Entity::delete_by_id(app_id).exec(&db).await.unwrap();
    workspaces::Entity::delete_by_id(workspace_id)
        .exec(&db)
        .await
        .unwrap();
    assert!(surface_rows(&db, workspace_id).await.is_empty());
}

#[tokio::test]
async fn a_record_for_a_workspace_that_is_not_there_is_an_error_not_a_row() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let gate = PgLlmCallGate::over(db.clone());
    let nowhere = surface_caller(Uuid::new_v4());
    assert!(gate.record(&nowhere, &usage("m", false, 1)).await.is_err());
    assert_eq!(every_row_count(&db).await, (0, 0));
}

/// The flags an operator set: `pause_llm_calls` on for `stopped` only.
struct Stopped(Uuid);

impl oxy_shared::feature_flags::FeatureFlags for Stopped {
    fn enabled(&self, key: &'static str, scope: oxy_shared::feature_flags::FlagScope) -> bool {
        key == oxy_feature_flags::PAUSE_LLM_CALLS
            && scope == oxy_shared::feature_flags::FlagScope::Org(self.0)
    }

    fn rollout_on(&self, _flag: &'static str) -> bool {
        false
    }
}

async fn org_of(db: &DatabaseConnection, app_id: Uuid) -> Uuid {
    apps::Entity::find_by_id(app_id)
        .one(db)
        .await
        .unwrap()
        .unwrap()
        .org_id
}

#[tokio::test]
async fn the_org_kill_switch_stops_every_caller_in_that_org_and_no_other() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let (workspace_id, app_id) = seed(&db).await;
    let org = org_of(&db, app_id).await;
    let agent_run = LlmCaller {
        workspace_id,
        source: LlmCallSource::AgentRun,
    };

    let stopped = PgLlmCallGate::with_flags(db.clone(), std::sync::Arc::new(Stopped(org)));
    for caller in [
        app_caller(workspace_id, app_id),
        surface_caller(workspace_id),
        agent_run.clone(),
    ] {
        assert_eq!(
            stopped.admit(&caller).await,
            Err(LlmRefusal::Suspended),
            "{caller:?}"
        );
    }

    // The app's own pause does not hide the org's: the caller is told the
    // switch that is not its to undo.
    let mut active: apps::ActiveModel = apps::Entity::find_by_id(app_id)
        .one(&db)
        .await
        .unwrap()
        .unwrap()
        .into();
    active.llm_paused = Set(true);
    active.update(&db).await.unwrap();
    assert_eq!(
        stopped.admit(&app_caller(workspace_id, app_id)).await,
        Err(LlmRefusal::Suspended)
    );

    let elsewhere =
        PgLlmCallGate::with_flags(db.clone(), std::sync::Arc::new(Stopped(Uuid::new_v4())));
    assert_eq!(
        elsewhere.admit(&app_caller(workspace_id, app_id)).await,
        Err(LlmRefusal::Paused),
        "another org's switch leaves the app's own pause"
    );
    for caller in [surface_caller(workspace_id), agent_run] {
        elsewhere
            .admit(&caller)
            .await
            .expect("another org's switch stops nothing here");
    }
    elsewhere
        .admit(&surface_caller(Uuid::new_v4()))
        .await
        .expect("a workspace with no row has no org to stop");
}
