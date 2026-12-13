//! The `ctx.llm.complete` usage row and the pause read, against Postgres: the
//! upsert adds across calls on one day and splits by model, the pause read
//! follows `apps.llm_paused`, and a deleted app takes its rows with it.

use chrono::{TimeZone, Utc};
use entity::{app_llm_usage_daily, apps, organizations, workspaces};
use oxy_custom_apps_host::host::llm_usage::{DbLedger, LlmLedger, Usage, UsageKey};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

async fn app(db: &DatabaseConnection) -> Uuid {
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org_id),
        name: Set("Llm Org".into()),
        slug: Set(format!("llm-{org_id}")),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(workspace_id),
        name: Set("Llm Workspace".into()),
        org_id: Set(Some(org_id)),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    let app_id = Uuid::new_v4();
    apps::ActiveModel {
        id: Set(app_id),
        slug: Set(format!("llm-{app_id}")),
        name: Set("Llm".into()),
        org_id: Set(org_id),
        project_id: Set(workspace_id),
        branch: Set("main".into()),
        source_repo: Set("llm/test".into()),
        status: Set("active".into()),
        source_type: Set("s3".into()),
        source_config: Set(serde_json::json!({})),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    app_id
}

fn key(app_id: Uuid) -> UsageKey {
    UsageKey {
        app_id,
        function_name: "read-bill".into(),
        environment: "production".into(),
    }
}

fn usage(model: &str, failed: bool, tokens: i64) -> Usage {
    Usage {
        model: model.into(),
        failed,
        input_tokens: tokens,
        output_tokens: tokens * 2,
        cache_read_tokens: 1,
        cache_write_tokens: 1,
    }
}

async fn rows(db: &DatabaseConnection, app_id: Uuid) -> Vec<app_llm_usage_daily::Model> {
    app_llm_usage_daily::Entity::find()
        .filter(app_llm_usage_daily::Column::AppId.eq(app_id))
        .order_by_asc(app_llm_usage_daily::Column::Model)
        .order_by_asc(app_llm_usage_daily::Column::Day)
        .all(db)
        .await
        .expect("read usage")
}

#[tokio::test]
async fn the_upsert_adds_across_calls_on_one_day_and_splits_by_model_and_day() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let app_id = app(&db).await;
    let ledger = DbLedger(&db);
    let morning = Utc.with_ymd_and_hms(2026, 12, 11, 8, 0, 0).unwrap();
    let evening = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();
    let next_day = Utc.with_ymd_and_hms(2026, 12, 12, 0, 0, 1).unwrap();
    let k = key(app_id);
    ledger
        .record(&k, &usage("m-a", false, 10), evening)
        .await
        .unwrap();
    ledger
        .record(&k, &usage("m-a", true, 0), morning)
        .await
        .unwrap();
    ledger
        .record(&k, &usage("m-b", false, 5), morning)
        .await
        .unwrap();
    ledger
        .record(&k, &usage("m-a", false, 1), next_day)
        .await
        .unwrap();

    let rows = rows(&db, app_id).await;
    assert_eq!(rows.len(), 3, "m-a on two days, m-b on one: {rows:?}");
    let day_one = &rows[0];
    assert_eq!(day_one.model, "m-a");
    assert_eq!((day_one.calls, day_one.failed_calls), (2, 1));
    assert_eq!((day_one.input_tokens, day_one.output_tokens), (10, 20));
    assert_eq!(
        (day_one.cache_read_tokens, day_one.cache_write_tokens),
        (1 + 1, 1 + 1),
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
}

#[tokio::test]
async fn the_pause_read_follows_the_column_and_an_unknown_app_is_not_paused() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let app_id = app(&db).await;
    let ledger = DbLedger(&db);
    assert!(!ledger.is_paused(app_id).await.unwrap());
    let mut active: apps::ActiveModel = apps::Entity::find_by_id(app_id)
        .one(&db)
        .await
        .unwrap()
        .unwrap()
        .into();
    active.llm_paused = Set(true);
    active.update(&db).await.unwrap();
    assert!(ledger.is_paused(app_id).await.unwrap());
    assert!(!ledger.is_paused(Uuid::new_v4()).await.unwrap());
}

#[tokio::test]
async fn deleting_the_app_deletes_its_rows() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let app_id = app(&db).await;
    DbLedger(&db)
        .record(&key(app_id), &usage("m", false, 1), Utc::now())
        .await
        .unwrap();
    apps::Entity::delete_by_id(app_id).exec(&db).await.unwrap();
    assert!(rows(&db, app_id).await.is_empty());
}
