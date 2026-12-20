//! The skew fallback's candidate query (`oxy_api_custom_apps_serve::skew`):
//! which earlier builds a lazy-chunk miss may be answered from. The rule is a
//! security one and lives only in the SQL: a build this environment's pointer
//! never served must never be a candidate, so a guessed file name cannot fetch
//! unreleased code from it.

use crate::common::{Schema, test_db_with};
use oxy_api_custom_apps_serve::skew::served_before;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

#[path = "../../../tooling/test-utils/harness/custom_apps/app_environments_fixture.rs"]
mod fixture;
use fixture::{seed_app, seed_build};

/// One pointer event, `minutes_ago` minutes in the past.
async fn event(
    db: &DatabaseConnection,
    app_id: Uuid,
    environment: &str,
    build: Uuid,
    minutes_ago: i64,
) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO app_environment_events (app_id, environment, build_id, action, at) \
         VALUES ($1, $2, $3, 'publish', now() - make_interval(mins => $4::int))",
        [
            app_id.into(),
            environment.into(),
            build.into(),
            (minutes_ago as i32).into(),
        ],
    ))
    .await
    .expect("seed event");
}

async fn label(db: &DatabaseConnection, pk: Uuid) -> String {
    use entity::app_builds;
    use sea_orm::EntityTrait;
    app_builds::Entity::find_by_id(pk)
        .one(db)
        .await
        .expect("read build")
        .expect("build row")
        .build_id
}

#[tokio::test(flavor = "multi_thread")]
async fn only_builds_this_environment_served_are_candidates() {
    let db = test_db_with(Schema::Central).await;
    let app = seed_app(&db).await;
    let other_app = seed_app(&db).await;

    let old = seed_build(&db, app, "old").await;
    let mid = seed_build(&db, app, "mid").await;
    let live = seed_build(&db, app, "live").await;
    let never_served = seed_build(&db, app, "never").await;
    let staging_only = seed_build(&db, app, "staging-only").await;
    let sandbox_only = seed_build(&db, app, "sandbox-only").await;
    let foreign = seed_build(&db, other_app, "foreign").await;

    // Production served old, then mid, then live (the pointer now).
    event(&db, app, "production", old, 30).await;
    event(&db, app, "production", mid, 20).await;
    event(&db, app, "production", live, 10).await;
    // Another environment of the same app served builds production did not.
    event(&db, app, "staging", staging_only, 5).await;
    event(&db, app, "dev-agent", sandbox_only, 4).await;
    // Another app's build, wrongly named by an event of this app (the join on
    // `b.app_id` must still refuse it).
    event(&db, app, "production", foreign, 3).await;

    let got = served_before(&db, app, "production", live)
        .await
        .expect("candidates");
    assert_eq!(
        got,
        vec![label(&db, mid).await, label(&db, old).await],
        "newest served first; the live build, the never-served build, another \
         environment's builds and another app's build are all absent"
    );
    assert!(!got.contains(&label(&db, never_served).await));
    assert!(!got.contains(&label(&db, live).await));

    // The same app's staging sees only what staging served, never production's.
    let staging = served_before(&db, app, "staging", live)
        .await
        .expect("staging");
    assert_eq!(staging, vec![label(&db, staging_only).await]);
}

#[tokio::test(flavor = "multi_thread")]
async fn at_most_five_candidates_and_a_rolled_back_pointer_is_skipped() {
    let db = test_db_with(Schema::Central).await;
    let app = seed_app(&db).await;
    let mut builds = Vec::new();
    for n in 0..8 {
        let b = seed_build(&db, app, &format!("b{n}")).await;
        event(&db, app, "production", b, 100 - n * 10).await;
        builds.push(b);
    }
    // Live is the newest: the five before it, newest first.
    let got = served_before(&db, app, "production", builds[7])
        .await
        .expect("candidates");
    let mut want = Vec::new();
    for b in builds[2..7].iter().rev() {
        want.push(label(&db, *b).await);
    }
    assert_eq!(got, want);

    // After a rollback to builds[3], the newer builds are still candidates and
    // the live one is excluded.
    let got = served_before(&db, app, "production", builds[3])
        .await
        .expect("candidates");
    assert_eq!(got.len(), 5);
    assert!(!got.contains(&label(&db, builds[3]).await));
    assert_eq!(got[0], label(&db, builds[7]).await);
}
