//! The demo fixture (`oxy dev seed --fixtures`, `seed_fixture`) against a real
//! Postgres and the real publish, promote and queue code.
//!
//! The seed runs with `compiled: true` directly: `seed_demo` compiles nothing,
//! and the queued runs are only made when the compile succeeded. Nothing
//! executes them here (no worker); the cases count the queue. The last case
//! runs r4's `store` through the real runner, on a compiled Postgres workspace
//! with an `oxymart` table, to pin the seeded failure's fingerprint to the one
//! the runtime records.

use std::collections::HashMap;

use airhouse::LOCAL_ORG_ID;
use chrono::{Duration, Utc};
use entity::{app_builds, app_environment_events, app_environments, app_functions, apps};
// The demo fixture, `oxy-custom-apps-seed`'s since custom-apps split C11c,
// reached through oxy-server's door.
use oxy_server::custom_apps_functions_door::custom_apps_functions::QueuedFunctionRuns;
use oxy_server::custom_apps_seed_door::seed_fixture::{
    self, Calendar, LIVE, Outcome, QUEUED_RUNS, RELEASES, bundle_releases, fixture_app_id,
    seeded_invocations,
};
use oxy_server::dev::seed::fixture as seed;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, ConnectionTrait, DatabaseBackend,
    DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Statement, Value,
};
use serde_json::json;
use uuid::Uuid;

use crate::common::{Schema, demo_workspace_id, examples_path, fresh_db, test_db_with};
use crate::custom_app_functions_fixture::{
    FunctionSpec, call_function_in, invocations, publish_app, seeded_tenant,
};
use crate::custom_app_functions_shape_zoo::{compile, write_config};

async fn seeded() -> DatabaseConnection {
    let db = test_db_with(Schema::All).await;
    seed::seed_demo(Some(examples_path()))
        .await
        .expect("seed_demo");
    db
}

async fn build(db: &DatabaseConnection) -> seed_fixture::Built {
    build_at(db, Utc::now()).await
}

/// [`build`] at a given seed time. The history's calendar is cut from it, and
/// how many quarter-hour `snapshot` runs a stretch holds depends on that
/// minute, so a case comparing two seeds' rows gives both the same `now`.
async fn build_at(db: &DatabaseConnection, now: chrono::DateTime<Utc>) -> seed_fixture::Built {
    match seed_fixture::seed_at(
        (
            db,
            &crate::publisher(),
            &QueuedFunctionRuns {
                queue: oxy_server::runtime_host::task_queue(),
            },
            &*crate::seed_moves(),
        ),
        demo_workspace_id(),
        true,
        seed::facts(),
        now,
    )
    .await
    .expect("the fixture seeds")
    {
        Outcome::Built(built) => built,
        other => panic!("expected a built fixture, got {other:?}"),
    }
}

async fn count(db: &DatabaseConnection, sql: &str, values: Vec<Value>) -> i64 {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            values,
        ))
        .await
        .expect("count")
        .expect("one row");
    row.try_get("", "n").expect("n")
}

/// Every row count the fixture writes, keyed by what it counts.
async fn footprint(db: &DatabaseConnection, app: Uuid) -> HashMap<&'static str, i64> {
    let mut out = HashMap::new();
    for (name, table) in [
        ("builds", "app_builds"),
        ("functions", "app_functions"),
        ("events", "app_environment_events"),
        ("invocations", "app_function_invocations"),
        ("vitals", "custom_app_event"),
    ] {
        let sql = format!("SELECT count(*) AS n FROM {table} WHERE app_id = $1");
        out.insert(name, count(db, &sql, vec![app.into()]).await);
    }
    out.insert("queued", queued_runs(db, app).await);
    out.insert("schedules", schedules(db, app).await.len() as i64);
    out
}

async fn queued_runs(db: &DatabaseConnection, app: Uuid) -> i64 {
    count(
        db,
        "SELECT count(*) AS n FROM agentic_task_queue \
         WHERE spec->>'kind' = 'app_function' AND spec->'payload'->>'app_id' = $1",
        vec![app.to_string().into()],
    )
    .await
}

/// The function schedule rows naming the app, by `target_ref`.
async fn schedules(db: &DatabaseConnection, app: Uuid) -> Vec<String> {
    db.query_all_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT target_ref FROM agentic_schedules WHERE target_ref LIKE $1 ORDER BY 1",
        vec![format!("{app}/%").into()],
    ))
    .await
    .expect("read schedules")
    .iter()
    .map(|r| r.try_get("", "target_ref").expect("target_ref"))
    .collect()
}

#[tokio::test]
async fn demo_fixture_publishes_five_builds_and_leaves_the_bad_release_live() {
    let db = seeded().await;
    let before = Utc::now();
    let built = build(&db).await;
    let app = fixture_app_id(LOCAL_ORG_ID);
    assert_eq!(
        built.app_id, app,
        "the row keeps the derived id through the publishes"
    );
    assert!(!built.rebuilt);
    assert_eq!(built.builds.len(), RELEASES);
    assert_eq!(built.queued, Ok(QUEUED_RUNS));

    let releases = bundle_releases();
    let rows = app_builds::Entity::find()
        .filter(app_builds::Column::AppId.eq(app))
        .order_by_asc(app_builds::Column::CreatedAt)
        .all(&db)
        .await
        .expect("builds");
    let ids: Vec<&str> = rows.iter().map(|b| b.build_id.as_str()).collect();
    let expected: Vec<&str> = releases.iter().map(|r| r.build_id.as_str()).collect();
    assert_eq!(ids, expected, "five builds, re-dated into release order");
    assert!(rows.iter().all(|b| b.validation_status == "passed"));

    let pointers: HashMap<String, Option<Uuid>> = app_environments::Entity::find()
        .filter(app_environments::Column::AppId.eq(app))
        .all(&db)
        .await
        .expect("environments")
        .into_iter()
        .map(|e| (e.name, e.build_id))
        .collect();
    assert_eq!(
        pointers["production"],
        Some(built.builds[LIVE - 1]),
        "r4, the bad one, is live"
    );
    assert_eq!(
        pointers["staging"],
        Some(built.builds[RELEASES - 1]),
        "r5 is on staging"
    );

    for (k, build) in built.builds.iter().enumerate() {
        let n = app_functions::Entity::find()
            .filter(app_functions::Column::BuildId.eq(*build))
            .all(&db)
            .await
            .expect("functions")
            .len();
        assert_eq!(n, releases[k].functions().len(), "r{} functions", k + 1);
    }
    let app_row = apps::Entity::find_by_id(app)
        .one(&db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(app_row.name, "Pulse (demo fixture)");
    assert!(app_row.published_at.is_some());

    assert_eq!(
        schedules(&db, app).await,
        vec![format!("{app}/digest"), format!("{app}/snapshot")],
        "production's schedules, registered by the real promotes"
    );
    assert_eq!(queued_runs(&db, app).await, QUEUED_RUNS as i64);
    let audits = count(
        &db,
        "SELECT count(*) AS n FROM audit_events WHERE target_id LIKE $1 \
         AND action IN ('app.environment.published', 'app.promoted')",
        vec![format!("{app}%").into()],
    )
    .await;
    assert_eq!(
        audits,
        (RELEASES + LIVE) as i64,
        "five publish rows and four promote rows"
    );
    assert_history_is_on_the_calendar(&db, app, &built, before).await;
}

async fn assert_history_is_on_the_calendar(
    db: &DatabaseConnection,
    app: Uuid,
    built: &seed_fixture::Built,
    before: chrono::DateTime<Utc>,
) {
    let events = app_environment_events::Entity::find()
        .filter(app_environment_events::Column::AppId.eq(app))
        .order_by_asc(app_environment_events::Column::At)
        .all(db)
        .await
        .expect("events");
    let production: Vec<_> = events
        .iter()
        .filter(|e| e.environment == "production")
        .collect();
    let promoted: Vec<Option<Uuid>> = production.iter().map(|e| e.build_id).collect();
    let want: Vec<Option<Uuid>> = built.builds[..LIVE].iter().copied().map(Some).collect();
    assert_eq!(promoted, want, "r1..r4 promoted in order, no rollback");
    assert!(production.iter().all(|e| e.action == "promote"));
    let span = before.fixed_offset() - events[0].at;
    assert!(span >= Duration::days(7) && span < Duration::days(7) + Duration::minutes(2));
    // The calendar is cut to the minute, so `before` is up to a minute past it.
    let live_for = before.fixed_offset() - production[LIVE - 1].at;
    assert!(live_for >= Duration::hours(6) && live_for < Duration::hours(6) + Duration::minutes(1));

    // The release timeline's numbers, read the way it reads them: per build.
    let rate = |failed: i64, calls: i64| failed as f64 / calls as f64;
    let mut sides = Vec::new();
    for build in &built.builds[..LIVE] {
        let calls = count(
            db,
            "SELECT count(*) AS n FROM app_function_invocations WHERE app_id = $1 AND build_id = $2",
            vec![app.into(), (*build).into()],
        )
        .await;
        let failed = count(
            db,
            "SELECT count(*) AS n FROM app_function_invocations WHERE app_id = $1 \
             AND build_id = $2 AND failure_fingerprint IS NOT NULL",
            vec![app.into(), (*build).into()],
        )
        .await;
        sides.push((calls, failed));
    }
    let (r3, r4) = (sides[2], sides[3]);
    assert!(r3.0 >= 50 && r4.0 >= 50, "{sides:?}");
    assert_eq!(r3.1, 0);
    assert!(
        r4.1 >= 3 && rate(r4.1, r4.0) > 2.0 * rate(r3.1, r3.0) + 0.01,
        "{sides:?}"
    );
    let unseeded = count(
        db,
        "SELECT count(*) AS n FROM app_function_invocations WHERE app_id = $1 AND created_at >= $2",
        vec![app.into(), before.fixed_offset().into()],
    )
    .await;
    assert_eq!(unseeded, 0, "every seeded row is in the past");
    let vitals_with_build = count(
        db,
        "SELECT count(*) AS n FROM custom_app_event WHERE app_id = $1 \
         AND event_name = 'oxy-web-vitals' AND payload->>'build' = $2 AND payload->>'path' = '/store'",
        vec![app.into(), built.builds[LIVE - 1].to_string().into()],
    )
    .await;
    assert!(
        vitals_with_build >= 30,
        "r4's /store vitals carry its build: {vitals_with_build}"
    );
}

#[tokio::test]
async fn demo_fixture_a_second_run_finds_it_present_and_writes_nothing() {
    let db = seeded().await;
    build(&db).await;
    let app = fixture_app_id(LOCAL_ORG_ID);
    let first = footprint(&db, app).await;
    let again = seed_fixture::seed(
        (
            &db,
            &crate::publisher(),
            &QueuedFunctionRuns {
                queue: oxy_server::runtime_host::task_queue(),
            },
            &*crate::seed_moves(),
        ),
        demo_workspace_id(),
        true,
        seed::facts(),
    )
    .await
    .expect("second run");
    assert!(matches!(again, Outcome::Present), "{again:?}");
    assert_eq!(
        footprint(&db, app).await,
        first,
        "nothing written, nothing queued"
    );
}

#[tokio::test]
async fn demo_fixture_a_fixture_older_than_a_day_is_rebuilt_on_the_current_time() {
    let db = seeded().await;
    let old = Utc::now() - Duration::days(3);
    build_at(&db, old).await;
    let app = fixture_app_id(LOCAL_ORG_ID);
    let first = footprint(&db, app).await;
    // The live release was promoted six hours before the (old) seed time.
    let promoted = |row: apps::Model| row.last_promoted_at.expect("promoted").with_timezone(&Utc);
    let before = promoted(
        apps::Entity::find_by_id(app)
            .one(&db)
            .await
            .unwrap()
            .unwrap(),
    );
    assert!(
        before < Utc::now() - Duration::days(2),
        "dated at the old seed"
    );
    let now = Utc::now();
    let rebuilt = build_at(&db, now).await;
    assert!(
        rebuilt.rebuilt,
        "an aged fixture is rebuilt, not left Present"
    );
    let after = promoted(
        apps::Entity::find_by_id(app)
            .one(&db)
            .await
            .unwrap()
            .unwrap(),
    );
    assert!(
        after > now - Duration::hours(7),
        "the release calendar moved forward to the new seed time: {after}"
    );
    // How many quarter-hour runs a stretch holds depends on the seed minute, so
    // only the structural rows are compared: the same fixture, nothing doubled.
    let now_fp = footprint(&db, app).await;
    for key in ["builds", "functions", "events", "schedules"] {
        assert_eq!(now_fp[key], first[key], "{key}: same rows, nothing doubled");
    }
    // And a second run straight after is Present again.
    let again = seed_fixture::seed_at(
        (
            &db,
            &crate::publisher(),
            &QueuedFunctionRuns {
                queue: oxy_server::runtime_host::task_queue(),
            },
            &*crate::seed_moves(),
        ),
        demo_workspace_id(),
        true,
        seed::facts(),
        now,
    )
    .await
    .expect("second run");
    assert!(matches!(again, Outcome::Present), "{again:?}");
}

#[tokio::test]
async fn demo_fixture_a_partial_fixture_is_removed_and_rebuilt() {
    let db = seeded().await;
    // One seed time for both seeds: the same calendar, so the same rows.
    let now = Utc::now();
    let first = build_at(&db, now).await;
    let app = fixture_app_id(LOCAL_ORG_ID);
    let full = footprint(&db, app).await;
    // A crash after the publishes, before the history.
    for table in ["app_function_invocations", "custom_app_event"] {
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("DELETE FROM {table} WHERE app_id = $1"),
            vec![app.into()],
        ))
        .await
        .expect("drop the history");
    }
    let rebuilt = build_at(&db, now).await;
    assert!(rebuilt.rebuilt);
    assert_ne!(
        rebuilt.builds, first.builds,
        "new build rows after the old app was removed"
    );
    let mut want = full.clone();
    want.insert("queued", full["queued"] * 2);
    assert_eq!(
        footprint(&db, app).await,
        want,
        "the same fixture again, nothing doubled"
    );
}

/// A seed that stopped after the first chunk of invocations: r1's rows are
/// there, the later chunks and every vitals row are not. Only the sentinel —
/// the last row a build writes — says the fixture is whole.
#[tokio::test]
async fn demo_fixture_a_seed_interrupted_mid_history_is_rebuilt() {
    let db = seeded().await;
    // One seed time for both seeds: the same calendar, so the same rows.
    let now = Utc::now();
    build_at(&db, now).await;
    let app = fixture_app_id(LOCAL_ORG_ID);
    let full = footprint(&db, app).await;
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM app_function_invocations WHERE app_id = $1 AND id NOT IN \
           (SELECT id FROM app_function_invocations WHERE app_id = $1 ORDER BY created_at LIMIT 500)",
        vec![app.into()],
    ))
    .await
    .expect("drop the later chunks");
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM custom_app_event WHERE app_id = $1",
        vec![app.into()],
    ))
    .await
    .expect("drop the vitals");
    let rebuilt = build_at(&db, now).await;
    assert!(rebuilt.rebuilt, "a partial history is not present");
    let mut want = full.clone();
    want.insert("queued", full["queued"] * 2);
    assert_eq!(footprint(&db, app).await, want, "the whole fixture again");
}

#[tokio::test]
async fn demo_fixture_clear_retires_its_schedules_and_removes_every_row() {
    let db = seeded().await;
    build(&db).await;
    let app = fixture_app_id(LOCAL_ORG_ID);
    assert_eq!(schedules(&db, app).await.len(), 2);
    assert_eq!(
        seed_fixture::clear_fixture((&db, &crate::publisher()))
            .await
            .expect("clear"),
        1
    );
    let left = footprint(&db, app).await;
    for (what, n) in &left {
        if *what != "queued" {
            assert_eq!(*n, 0, "{what} left behind");
        }
    }
    assert!(
        apps::Entity::find_by_id(app)
            .one(&db)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        seed_fixture::clear_fixture((&db, &crate::publisher()))
            .await
            .expect("clear again"),
        0
    );
}

#[tokio::test]
async fn demo_fixture_leaves_a_developers_own_pulse_demo_alone() {
    let db = seeded().await;
    let theirs = Uuid::new_v4();
    let now = Utc::now().fixed_offset();
    apps::ActiveModel {
        id: ActiveValue::Set(theirs),
        slug: ActiveValue::Set("pulse-demo".into()),
        name: ActiveValue::Set("Mine".into()),
        org_id: ActiveValue::Set(LOCAL_ORG_ID),
        project_id: ActiveValue::Set(demo_workspace_id()),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("me/mine".into()),
        status: ActiveValue::Set("created".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(json!({})),
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
        ..Default::default()
    }
    .insert(&db)
    .await
    .expect("a developer's own app");
    let outcome = seed_fixture::seed(
        (
            &db,
            &crate::publisher(),
            &QueuedFunctionRuns {
                queue: oxy_server::runtime_host::task_queue(),
            },
            &*crate::seed_moves(),
        ),
        demo_workspace_id(),
        true,
        seed::facts(),
    )
    .await
    .expect("seed");
    assert!(matches!(outcome, Outcome::Foreign), "{outcome:?}");
    assert_eq!(
        seed_fixture::clear_fixture((&db, &crate::publisher()))
            .await
            .expect("clear"),
        0
    );
    let row = apps::Entity::find_by_id(theirs)
        .one(&db)
        .await
        .unwrap()
        .expect("still there");
    assert_eq!(row.name, "Mine");
    let builds = count(
        &db,
        "SELECT count(*) AS n FROM app_builds WHERE app_id = $1",
        vec![theirs.into()],
    )
    .await;
    assert_eq!(builds, 0);
}

/// r4's real `store`, run by the real runner on a stale store id, records the
/// fingerprint the seeded r4 failures carry — so Issues shows one issue, not
/// two, once the queued runs have run on a dev box.
#[tokio::test]
async fn demo_fixture_r4s_real_failure_has_the_seeded_fingerprint() {
    let t = seeded_tenant().await;
    let (pg, url) = fresh_db(Schema::Central).await;
    pg.execute_unprepared(
        "CREATE TABLE oxymart (\"Store\" int, \"Weekly_Sales\" numeric, \"Holiday_Flag\" int);
         INSERT INTO oxymart VALUES (7, 1000000, 0), (7, 1500000, 1), (8, 900000, 0);",
    )
    .await
    .expect("an oxymart table");
    let root = write_config(&postgres_entry(&url));
    let workspace = compile(&t, root.path()).await;

    let r4 = &bundle_releases()[LIVE - 1];
    let spec = |name: &'static str| FunctionSpec {
        name,
        manifest: r4.manifest()["functions"][name].clone(),
        js: Box::leak(
            String::from_utf8(r4.files[&format!("functions/{name}.js")].clone())
                .expect("UTF-8")
                .into_boxed_str(),
        ),
    };
    let published = publish_app(
        &t,
        "pulse-r4",
        workspace,
        &[spec("store"), spec("snapshot")],
    )
    .await;
    let call = |name: &'static str, body: serde_json::Value| {
        let org = t.org_slug.clone();
        async move { call_function_in(&org, "pulse-r4", name, body).await }
    };
    let snap = call("snapshot", json!({})).await;
    assert_eq!(
        snap.frame("done").and_then(|d| d["status"].as_u64()),
        Some(200),
        "{}",
        snap.raw
    );
    // The real store, reading the snapshot the real schedule writes: rank 1.
    let ok = call("store", json!({ "store": 7 })).await;
    assert_eq!(
        ok.frame("done").and_then(|d| d["status"].as_u64()),
        Some(200),
        "{}",
        ok.raw
    );
    assert_eq!(
        ok.frame("data").map(|d| d["rank"].clone()),
        Some(json!(1)),
        "{}",
        ok.raw
    );
    call("store", json!({ "store": 9999 })).await;

    let rows = invocations(&t.db, published.app_id, "store").await;
    let failed: Vec<_> = rows.iter().filter(|r| r.status == "error").collect();
    assert_eq!(
        failed.len(),
        1,
        "the stale id fails, the real one does not: {rows:?}"
    );
    let seeded = seeded_invocations(Uuid::new_v4(), &Calendar::at(Utc::now()), Uuid::nil())
        .into_iter()
        .find_map(|r| r.fingerprint)
        .expect("the history has r4's failure");
    assert_eq!(
        failed[0].failure_fingerprint.as_deref(),
        Some(seeded.as_str()),
        "the runtime recorded {:?}",
        failed[0].error
    );
}

/// `url` as a `config.yml` Postgres entry named `pg`, its password parked in
/// an env var (an inline one is redacted by the compile).
fn postgres_entry(url: &str) -> String {
    let url = url::Url::parse(url).expect("fresh_db hands back a URL");
    let var = format!("DEMO_FIXTURE_PG_PASSWORD_{}", Uuid::new_v4().simple());
    // SAFETY: nextest runs each test in its own process, and this is set before
    // any connector resolves it.
    unsafe { std::env::set_var(&var, url.password().unwrap_or_default()) };
    format!(
        "  - name: pg\n    type: postgres\n    host: {host}\n    port: \"{port}\"\n    \
         user: {user}\n    password_var: {var}\n    database: {database}\n",
        host = url.host_str().expect("host"),
        port = url.port().unwrap_or(5432),
        user = url.username(),
        database = url.path().trim_start_matches('/'),
    )
}

/// What the harness cannot fill, so the check may find empty here: the seed is
/// run without a compile (no revisions) and with `OXY_GLOBAL_ADMINS` stripped
/// (nobody is bound to the Local org, so the Demo workspace has no thread owner).
const HARNESS_GAPS: [&str; 2] = [
    "/ide files and compiled model",
    "Home and Chat, staff and Demo workspace",
];

/// The seed manifest (`oxy dev seed --check`) against a real seeded schema: every
/// query runs (a renamed table is an ERROR, not a quiet zero), every surface the
/// seed fills has rows, and emptying one makes the check fail.
#[tokio::test]
async fn seed_manifest_every_query_runs_and_an_emptied_surface_fails_the_check() {
    use oxy_server::dev::seed::manifest::{SURFACES, Verdict, evaluate, render};

    let db = seeded().await;
    build(&db).await;
    let results = evaluate(&db, SURFACES).await;
    for (surface, verdict) in &results {
        assert!(
            !matches!(verdict, Verdict::Error(_)),
            "{}: the manifest query does not run on the migrated schema: {verdict:?}",
            surface.name
        );
        if matches!(verdict, Verdict::Empty) {
            assert!(
                HARNESS_GAPS.contains(&surface.name),
                "{}: the seed left a surface it fills empty",
                surface.name
            );
        }
    }
    let rows_of = |name: &str, results: &[(&oxy_server::dev::seed::manifest::Surface, Verdict)]| {
        results
            .iter()
            .find(|(s, _)| s.name == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| panic!("no surface named {name}"))
    };
    const INVOCATIONS: &str = "App console: overview and functions (pulse-demo)";
    assert!(matches!(rows_of(INVOCATIONS, &results), Verdict::Rows(n) if n > 0));
    assert!(
        matches!(rows_of("Home and Chat, Acme personas", &results), Verdict::Rows(n) if n > 0),
        "the Acme personas see threads in Acme's workspace"
    );

    // Empty one seeded surface: the check must say EMPTY and fail.
    db.execute_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "DELETE FROM app_function_invocations",
    ))
    .await
    .expect("empty the surface");
    let after = evaluate(&db, SURFACES).await;
    assert_eq!(rows_of(INVOCATIONS, &after), Verdict::Empty);
    let (table, ok) = render(&after);
    assert!(!ok, "an empty seeded surface fails the check:\n{table}");
    assert!(table.contains("EMPTY"), "{table}");
}

/// The seed's re-dating against a database, with "now" passed in (two real runs back to back
/// prove nothing: a seeded thread is moved only when it is more than 30 minutes off its target).
/// A second run three days later moves every seeded anomaly and thread by exactly three days,
/// adds no rows, and leaves a thread and an anomaly the seed did not write where they were.
#[tokio::test]
async fn reseeding_three_days_later_moves_seeded_rows_and_leaves_the_users() {
    use chrono::TimeZone;
    use oxy_server::dev::seed::reseed_threads_and_anomalies_at;

    let db = seeded().await;
    let ws = demo_workspace_id();
    let t0 = Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap();
    reseed_threads_and_anomalies_at(&db, ws, t0)
        .await
        .expect("first reseed");
    let (user_thread, user_anomaly) = insert_user_rows(&db, ws).await;

    let before = reseed_snapshot(&db).await;
    assert!(
        before.threads.len() > 1,
        "the seed wrote threads besides the user's"
    );
    assert!(
        before.anomalies.len() > 1,
        "the seed wrote anomalies besides the user's"
    );

    let three_days = Duration::days(3);
    reseed_threads_and_anomalies_at(&db, ws, t0 + three_days)
        .await
        .expect("second reseed");
    let after = reseed_snapshot(&db).await;

    assert_eq!(
        before.thread_ids(),
        after.thread_ids(),
        "no thread added or removed"
    );
    assert_eq!(
        before.anomaly_ids(),
        after.anomaly_ids(),
        "the anomaly ids are stable and none was added"
    );
    for (id, was) in &before.threads {
        let now = after.threads[id];
        let want = if *id == user_thread {
            *was
        } else {
            *was + three_days
        };
        assert_eq!(
            now, want,
            "thread {id}: the seed's move to the new now, the user's none"
        );
    }
    for (id, (start, detected)) in &before.anomalies {
        let (start_now, detected_now) = after.anomalies[id];
        let by = if *id == user_anomaly {
            Duration::zero()
        } else {
            three_days
        };
        assert_eq!(start_now, *start + by, "anomaly {id} period");
        assert_eq!(detected_now, *detected + by, "anomaly {id} detection");
    }
}

/// A reseed may land a seeded anomaly on the day another seeded anomaly of the same measure
/// still holds: `revenue-drop` (2 days back) and `revenue-dip` (11) are 9 days apart, the order
/// pair (5 and 17) 12. Rows moved one at a time hit the one-anomaly-per-period index; this was
/// the case above failing on main once the real "now" was 9 days past its fixed `t0`.
#[tokio::test]
async fn reseeding_onto_another_seeded_anomalys_day_succeeds() {
    use chrono::TimeZone;
    use oxy_server::dev::seed::reseed_threads_and_anomalies_at;

    let db = seeded().await;
    let ws = demo_workspace_id();
    let t0 = Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap();
    let ids = |s: &ReseedSnapshot| s.anomaly_ids();
    reseed_threads_and_anomalies_at(&db, ws, t0)
        .await
        .expect("reseed at t0");
    let first = ids(&reseed_snapshot(&db).await);
    for (label, at) in [
        ("9 days on", t0 + Duration::days(9)),
        ("12 more days on", t0 + Duration::days(21)),
        ("21 days back", t0),
    ] {
        reseed_threads_and_anomalies_at(&db, ws, at)
            .await
            .unwrap_or_else(|e| panic!("reseed {label}: {e:?}"));
        assert_eq!(
            ids(&reseed_snapshot(&db).await),
            first,
            "{label}: no anomaly added or lost"
        );
    }
}

/// Re-dating by any whole number of days, either way, lands every seeded anomaly on its new day.
/// The case above moves forward only, and in the seed's order a forward move never collided:
/// what did was a move *back* by the gap between two seeded anomalies of one measure (9 days,
/// or 12), which is the shape of the failure on main (seeded at the real date, re-dated to an
/// earlier fixed one). This case goes back and forward by every gap up to 20 days.
#[tokio::test]
async fn redating_by_the_gap_between_two_seeded_anomalies_collides_with_nothing() {
    use chrono::TimeZone;
    use oxy_server::dev::seed::reseed_threads_and_anomalies_at;

    let db = seeded().await;
    let ws = demo_workspace_id();
    let t0 = Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap();
    reseed_threads_and_anomalies_at(&db, ws, t0)
        .await
        .expect("the seed at a fixed date");
    let home = reseed_snapshot(&db).await;
    assert!(home.anomalies.len() > 1, "the seed wrote anomalies");

    for days in (1..=20).flat_map(|d| [d, -d]) {
        let by = Duration::days(days);
        reseed_threads_and_anomalies_at(&db, ws, t0 + by)
            .await
            .unwrap_or_else(|e| panic!("re-dated by {days} days: {e:?}"));
        let moved = reseed_snapshot(&db).await;
        for (id, (start, _)) in &home.anomalies {
            assert_eq!(
                moved.anomalies[id].0,
                *start + by,
                "anomaly {id}, {days} days"
            );
        }
        reseed_threads_and_anomalies_at(&db, ws, t0)
            .await
            .unwrap_or_else(|e| panic!("back from {days} days: {e:?}"));
    }
    assert_eq!(reseed_snapshot(&db).await.anomalies, home.anomalies);
}

type Stamp = chrono::DateTime<chrono::FixedOffset>;

/// Every thread's `created_at` and every anomaly's `(period_start, detected_at)`, by id.
struct ReseedSnapshot {
    threads: HashMap<Uuid, Stamp>,
    anomalies: HashMap<Uuid, (Stamp, Stamp)>,
}

impl ReseedSnapshot {
    fn thread_ids(&self) -> std::collections::BTreeSet<Uuid> {
        self.threads.keys().copied().collect()
    }
    fn anomaly_ids(&self) -> std::collections::BTreeSet<Uuid> {
        self.anomalies.keys().copied().collect()
    }
}

async fn reseed_snapshot(db: &DatabaseConnection) -> ReseedSnapshot {
    use entity::{metric_anomalies, threads};
    ReseedSnapshot {
        threads: threads::Entity::find()
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|t| (t.id, t.created_at))
            .collect(),
        anomalies: metric_anomalies::Entity::find()
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|a| (a.id, (a.period_start, a.detected_at)))
            .collect(),
    }
}

/// A thread and an anomaly a person made: not the seed's ids, dated long before either run.
async fn insert_user_rows(db: &DatabaseConnection, ws: Uuid) -> (Uuid, Uuid) {
    use chrono::TimeZone;

    let long_ago = Utc
        .with_ymd_and_hms(2020, 1, 1, 0, 0, 0)
        .unwrap()
        .fixed_offset();
    (
        insert_user_thread(db, ws, long_ago).await,
        insert_user_anomaly(db, ws, long_ago).await,
    )
}

async fn insert_user_thread(db: &DatabaseConnection, ws: Uuid, at: Stamp) -> Uuid {
    use entity::threads;
    let thread = Uuid::new_v4();
    threads::ActiveModel {
        id: ActiveValue::Set(thread),
        title: ActiveValue::Set("my own thread".into()),
        input: ActiveValue::Set(String::new()),
        output: ActiveValue::Set(String::new()),
        source: ActiveValue::Set(String::new()),
        source_type: ActiveValue::Set("agentic".into()),
        references: ActiveValue::Set("[]".into()),
        created_at: ActiveValue::Set(at),
        project_id: ActiveValue::Set(ws),
        is_processing: ActiveValue::Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("a user thread");
    thread
}

async fn insert_user_anomaly(db: &DatabaseConnection, ws: Uuid, at: Stamp) -> Uuid {
    use entity::metric_anomalies;
    let anomaly = Uuid::new_v4();
    metric_anomalies::ActiveModel {
        id: ActiveValue::Set(anomaly),
        workspace_id: ActiveValue::Set(ws),
        measure: ActiveValue::Set("orders.total_orders".into()),
        time_dimension: ActiveValue::Set("orders.order_date".into()),
        granularity: ActiveValue::Set("day".into()),
        period_start: ActiveValue::Set(at),
        period_end: ActiveValue::Set(at),
        observed: ActiveValue::Set(1.0),
        expected: ActiveValue::Set(2.0),
        lower_bound: ActiveValue::Set(0.0),
        upper_bound: ActiveValue::Set(3.0),
        z_score: ActiveValue::Set(-1.0),
        severity: ActiveValue::Set("low".into()),
        status: ActiveValue::Set("new".into()),
        dimension_key: ActiveValue::Set(String::new()),
        detected_at: ActiveValue::Set(at),
        updated_at: ActiveValue::Set(at),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("a user anomaly");
    anomaly
}
