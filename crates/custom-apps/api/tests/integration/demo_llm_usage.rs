//! The demo seed's Model calls counts (`oxy-custom-apps-seed`'s `seed_llm_usage`)
//! against a real Postgres, read the way the app console reads them
//! (`llm_usage::roll_up`): the example app's functions, both environments, 14 days
//! ending yesterday, failed calls and cache reads; a re-seed sets the values and
//! never adds to them.

use std::collections::BTreeSet;

use airhouse::LOCAL_ORG_ID;
use chrono::{Duration, TimeZone, Utc};
use entity::app_llm_usage_daily;
use entity::prelude::AppLlmUsageDaily;
use oxy_api_custom_apps::admin::apps::llm_usage::{LlmUsageResponse, UsageRow, roll_up};
use oxy_server::custom_apps_seed_door::seed_llm_usage::{
    DAYS, default_model, seed_example_llm_usage, seeded_days,
};
use oxy_server::dev::seed::fixture as seed;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, Statement};
use uuid::Uuid;

use crate::common::{Schema, examples_path, test_db_with};

/// The example app the seed deploys into the Local org, found by what it is.
async fn example_app(db: &DatabaseConnection) -> Uuid {
    use entity::apps;
    use sea_orm::{ColumnTrait, QueryFilter};
    apps::Entity::find()
        .filter(apps::Column::OrgId.eq(LOCAL_ORG_ID))
        .filter(apps::Column::Slug.eq("oxy-starter"))
        .one(db)
        .await
        .expect("query the example app")
        .expect("the seed deploys oxy-starter into the Local org")
        .id
}

async fn seeded() -> DatabaseConnection {
    let db = test_db_with(Schema::All).await;
    seed::seed_demo(Some(examples_path()))
        .await
        .expect("seed_demo");
    db
}

/// What the console's read returns for `app`, over the whole window.
async fn console_read(db: &DatabaseConnection, app: Uuid) -> LlmUsageResponse {
    use sea_orm::{ColumnTrait, QueryFilter};
    let rows = AppLlmUsageDaily::find()
        .filter(app_llm_usage_daily::Column::AppId.eq(app))
        .all(db)
        .await
        .expect("read the rows")
        .into_iter()
        .map(UsageRow::from)
        .collect();
    roll_up(rows, false, 30)
}

fn functions_of(read: &LlmUsageResponse) -> BTreeSet<(String, String)> {
    read.by_function
        .iter()
        .map(|f| (f.function_name.clone(), f.environment.clone()))
        .collect()
}

#[tokio::test]
async fn demo_llm_usage_the_example_app_shows_its_functions_days_failures_and_cache() {
    let db = seeded().await;
    let read = console_read(&db, example_app(&db).await).await;

    let expected: BTreeSet<_> = ["explain-holiday-weeks", "explain-top-stores"]
        .into_iter()
        .flat_map(|f| ["production", "staging"].map(|e| (f.to_string(), e.to_string())))
        .collect();
    assert_eq!(functions_of(&read), expected, "{:?}", read.by_function);

    // Fourteen contiguous days, the last of them the day before the seed ran.
    let days: Vec<_> = read.by_day.iter().map(|d| d.day.clone()).collect();
    assert_eq!(days.len(), DAYS as usize, "{days:?}");
    let last = days.last().unwrap().parse::<chrono::NaiveDate>().unwrap();
    let noon_after = (last + Duration::days(1)).and_hms_opt(12, 0, 0).unwrap();
    let want: Vec<_> = seeded_days(noon_after.and_utc())
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(days, want, "contiguous, oldest first, ending on one day");

    assert!(read.total.failed_calls > 0, "{:?}", read.total);
    assert!(read.total.cache_read_tokens > 0, "{:?}", read.total);
    assert!(read.total.calls > read.total.failed_calls);
    assert!(read.total.cost_usd.is_some(), "a priced model");

    // The one model is the one the workspace's default agent uses, from its config.
    let model = default_model(&examples_path()).expect("examples names a default model");
    let models: Vec<_> = read.by_model.iter().map(|m| m.model.clone()).collect();
    assert_eq!(models, vec![model]);
}

async fn rows(db: &DatabaseConnection) -> Vec<app_llm_usage_daily::Model> {
    let mut all = AppLlmUsageDaily::find().all(db).await.expect("rows");
    all.sort_by_key(|r| {
        (
            r.app_id,
            r.function_name.clone(),
            r.environment.clone(),
            r.day,
        )
    });
    all
}

#[tokio::test]
async fn demo_llm_usage_a_reseed_sets_the_values_and_never_adds_to_them() {
    let db = seeded().await;
    let now = Utc
        .with_ymd_and_hms(2026, 12, 13, 9, 30, 0)
        .single()
        .unwrap();
    let dir = examples_path();
    let run = || seed_example_llm_usage(&db, seed::facts().is_local_db, &dir, now);

    db.execute_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "DELETE FROM app_llm_usage_daily",
    ))
    .await
    .expect("empty the table");
    run().await.expect("first run");
    let first = rows(&db).await;
    assert!(!first.is_empty());
    run().await.expect("second run");
    assert_eq!(rows(&db).await, first, "a second run changes nothing");

    // A row that drifted (the real writer adds) goes back to its seeded value.
    db.execute_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "UPDATE app_llm_usage_daily SET calls = calls + 100, failed_calls = 0",
    ))
    .await
    .expect("drift every row");
    run().await.expect("third run");
    assert_eq!(
        rows(&db).await,
        first,
        "set to the seeded value, not added to"
    );
}
