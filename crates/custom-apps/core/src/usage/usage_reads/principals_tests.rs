//! No usage read counts a platform service principal, in either store.
//!
//! The SQL helpers are checked as text. The readers are checked against a real
//! Postgres (`OXY_DATABASE_URL`, skipped when unset) and the in-memory
//! Airhouse (`FakeAirhouse`): one history, read from Postgres, then copied to
//! Airhouse and read again, with the same answers required of both.
//!
//! The history: a person (Ada) and an enrolled crew member whose manager named
//! them `service:crew` use app A; the external monitor (`service:monitor-…`, no
//! email) loads app A more recently than either of them, fires an `oxy-error`
//! there, and is the only one ever to open app B.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use entity::{
    apps, custom_app_event, custom_app_view_event, org_frontline_members, organizations, users,
    workspaces,
};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, DatabaseConnection};
use uuid::Uuid;

use super::*;
use crate::usage_fixtures::FakeAirhouse;
use crate::usage_reads::{
    Customers, ErrorRow, Reads, ReportApp, ReportWindow, Summary, ViewRow, apps_seen_before,
    event_groups, event_occurrences, last_views, report_usage, summary, viewers_by_window,
    visitors,
};

#[test]
fn the_postgres_condition_is_the_rule_on_the_column_named() {
    let condition = not_service!("v.user_id");
    assert!(condition.starts_with("v.user_id NOT IN (SELECT u.id FROM users u "));
    assert!(condition.contains("u.email IS NULL AND u.name LIKE 'service:%'"));
    assert!(condition.contains("NOT EXISTS (SELECT 1 FROM org_frontline_members f"));
    assert_eq!(
        service_users!(),
        &condition["v.user_id NOT IN (".len()..condition.len() - 1]
    );
}

#[test]
fn the_airhouse_condition_names_each_service_and_nothing_without_one() {
    assert_eq!(without_services(&[]), "");
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    assert_eq!(
        without_services(&[a, b]),
        format!(" AND user_id NOT IN ('{a}', '{b}')")
    );
}

#[test]
fn the_people_relation_leaves_the_services_out_before_it_deduplicates() {
    let (app, service) = (Uuid::from_u128(5), Uuid::from_u128(6));
    let sql = super::super::facts_without(&[app], None, None, &[service]);
    let exclusion = sql.find(&format!("user_id NOT IN ('{service}')")).unwrap();
    assert!(exclusion < sql.find("QUALIFY").unwrap(), "{sql}");
    assert!(!super::super::facts(&[app], None, None).contains("NOT IN"));
}

const BUDGET: Duration = Duration::from_secs(60);

/// The history above, in Postgres.
struct World {
    db: DatabaseConnection,
    workspace_id: Uuid,
    /// App A, which Ada and the crew member use and the monitor watches.
    used: Uuid,
    /// App B, which only the monitor has ever opened.
    watched: Uuid,
    ada: Uuid,
    crew: Uuid,
    monitor: Uuid,
    /// Ada's latest view of app A: its last real view.
    last_real_view: DateTime<Utc>,
    now: DateTime<Utc>,
}

impl World {
    fn apps(&self) -> Vec<ReportApp> {
        [self.used, self.watched]
            .map(|app_id| ReportApp {
                app_id,
                workspace_id: self.workspace_id,
            })
            .to_vec()
    }

    fn week_ago(&self) -> DateTime<Utc> {
        self.now - chrono::Duration::days(7)
    }
}

async fn seed_org(db: &DatabaseConnection) -> (Uuid, Uuid) {
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org_id),
        name: Set("Monitored Org".into()),
        slug: Set(format!("monitored-{org_id}")),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(workspace_id),
        name: Set("Monitored Workspace".into()),
        org_id: Set(Some(org_id)),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    (org_id, workspace_id)
}

async fn seed_app(db: &DatabaseConnection, org_id: Uuid, workspace_id: Uuid) -> Uuid {
    let app_id = Uuid::new_v4();
    apps::ActiveModel {
        id: Set(app_id),
        slug: Set(format!("monitored-{app_id}")),
        name: Set("Monitored App".into()),
        org_id: Set(org_id),
        project_id: Set(workspace_id),
        branch: Set("main".into()),
        source_repo: Set("usage/test".into()),
        status: Set("active".into()),
        source_type: Set("s3".into()),
        source_config: Set(serde_json::json!({})),
        published_at: Set(Some(Utc::now().into())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    app_id
}

async fn seed_user(db: &DatabaseConnection, name: &str, email: Option<String>) -> Uuid {
    let id = Uuid::new_v4();
    users::ActiveModel {
        id: Set(id),
        email: Set(email),
        name: Set(name.to_string()),
        picture: Set(None),
        email_verified: Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed user");
    id
}

async fn enrol_crew(db: &DatabaseConnection, org_id: Uuid, user_id: Uuid) {
    org_frontline_members::ActiveModel {
        org_id: Set(org_id),
        user_id: Set(user_id),
        status: Set(org_frontline_members::STATUS_ACTIVE.to_string()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("enrol the crew member");
}

/// One production view of `app_id` by `user_id` at `at`, in a session of its
/// own.
async fn view(db: &DatabaseConnection, app_id: Uuid, user_id: Uuid, at: DateTime<Utc>) {
    custom_app_view_event::ActiveModel {
        id: Set(Uuid::new_v4()),
        app_id: Set(app_id),
        user_id: Set(user_id),
        user_email: Set(String::new()),
        session_id: Set(Uuid::new_v4()),
        viewed_at: Set(at.fixed_offset()),
        referrer: Set(None),
        user_agent_class: Set("browser".into()),
        source: Set("subpath".into()),
        app_role: Set(None),
        org_role: Set(None),
        environment: Set("production".into()),
    }
    .insert(db)
    .await
    .expect("seed a view");
}

async fn event(
    db: &DatabaseConnection,
    app_id: Uuid,
    user_id: Uuid,
    name: &str,
    at: DateTime<Utc>,
) {
    custom_app_event::ActiveModel {
        id: Set(Uuid::new_v4()),
        app_id: Set(app_id),
        user_id: Set(user_id),
        user_email: Set(String::new()),
        session_id: Set(Uuid::new_v4()),
        event_name: Set(name.to_string()),
        payload: Set(serde_json::json!({})),
        occurred_at: Set(at.fixed_offset()),
        environment: Set("production".into()),
    }
    .insert(db)
    .await
    .expect("seed an event");
}

async fn world(db: DatabaseConnection) -> World {
    let (org_id, workspace_id) = seed_org(&db).await;
    let used = seed_app(&db, org_id, workspace_id).await;
    let watched = seed_app(&db, org_id, workspace_id).await;
    let ada = seed_user(&db, "Ada", Some(format!("ada-{used}@example.com"))).await;
    let crew = seed_user(&db, "service:crew", None).await;
    enrol_crew(&db, org_id, crew).await;
    let monitor = seed_user(
        &db,
        &format!("service:monitor-{}", &used.simple().to_string()[..8]),
        None,
    )
    .await;
    // Whole microseconds: the precision both stores keep.
    let now = DateTime::from_timestamp_micros(Utc::now().timestamp_micros()).unwrap();
    let hours = |h: i64| now - chrono::Duration::hours(h);
    for (app, user, h) in [
        (used, ada, 2),
        (used, ada, 3),
        (used, ada, 200),
        (used, crew, 4),
        (used, monitor, 1),
        (used, monitor, 150),
        (used, monitor, 250),
        (watched, monitor, 5),
        (watched, monitor, 300),
    ] {
        view(&db, app, user, hours(h)).await;
    }
    event(&db, used, ada, "export-clicked", hours(2)).await;
    event(&db, used, monitor, "oxy-error", hours(1)).await;
    event(&db, used, monitor, "oxy-error", hours(160)).await;
    World {
        db,
        workspace_id,
        used,
        watched,
        ada,
        crew,
        monitor,
        last_real_view: hours(2),
        now,
    }
}

/// Every reader's answer about the world, from whichever store answers.
#[derive(Debug, PartialEq)]
struct Answers {
    used: Summary,
    watched: Summary,
    visitors: Vec<(Uuid, i64)>,
    events: Vec<(String, i64)>,
    errors_seen: usize,
    last_views: Vec<(Uuid, DateTime<Utc>, Option<DateTime<Utc>>)>,
    viewers: Vec<(Uuid, Uuid, i64)>,
    report: (Vec<ViewRow>, Vec<ErrorRow>, Vec<(Uuid, i64, i64)>),
    seen_before: Vec<Uuid>,
}

async fn answers(world: &World, fake: &Arc<FakeAirhouse>) -> Answers {
    let sink = fake.sink();
    let reads = Reads {
        db: &world.db,
        sink: sink.as_ref(),
    };
    let since = world.week_ago();
    let used = summary(reads, world.used, since).await.expect("summary");
    let watched = summary(reads, world.watched, since).await.expect("summary");
    let mut visitors: Vec<(Uuid, i64)> = visitors(reads, world.used, since, 50)
        .await
        .expect("visitors")
        .into_iter()
        .map(|v| (v.user_id, v.views))
        .collect();
    visitors.sort();
    let events = event_groups(reads, world.used, since, 50)
        .await
        .expect("event groups")
        .into_iter()
        .map(|g| (g.event_name, g.count))
        .collect();
    let errors_seen = event_occurrences(reads, world.used, "oxy-error", since, 50)
        .await
        .expect("occurrences")
        .len();
    let (last_views, viewers) = lists(world, reads).await;
    let report = report(world, reads).await;
    let mut seen_before: Vec<Uuid> = apps_seen_before(
        reads,
        &world.apps(),
        world.now - chrono::Duration::hours(100),
    )
    .await
    .expect("seen before")
    .into_iter()
    .collect();
    seen_before.sort();
    Answers {
        used,
        watched,
        visitors,
        events,
        errors_seen,
        last_views,
        viewers,
        report,
        seen_before,
    }
}

type LastView = (Uuid, DateTime<Utc>, Option<DateTime<Utc>>);

/// The apps list's and the platform facts' reads.
async fn lists(world: &World, reads: Reads<'_>) -> (Vec<LastView>, Vec<(Uuid, Uuid, i64)>) {
    let customers = Customers {
        staff: &[],
        since: world.week_ago(),
    };
    let mut last: Vec<LastView> = last_views(reads, &world.apps(), Some(customers))
        .await
        .expect("last views")
        .into_values()
        .map(|l| (l.app_id, l.anyone, l.customer))
        .collect();
    last.sort();
    let mut viewers: Vec<(Uuid, Uuid, i64)> =
        viewers_by_window(reads, &world.apps(), &[(world.week_ago(), world.now)])
            .await
            .expect("viewers")
            .into_iter()
            .map(|v| (v.app_id, v.user_id, v.views))
            .collect();
    viewers.sort();
    (last, viewers)
}

/// The weekly report's read, sorted.
async fn report(
    world: &World,
    reads: Reads<'_>,
) -> (Vec<ViewRow>, Vec<ErrorRow>, Vec<(Uuid, i64, i64)>) {
    let window = ReportWindow {
        previous_start: world.now - chrono::Duration::days(14),
        start: world.week_ago(),
        end: world.now + chrono::Duration::seconds(1),
    };
    let found = report_usage(reads, &world.apps(), window)
        .await
        .expect("report");
    let mut people: Vec<(Uuid, i64, i64)> = found
        .people
        .into_iter()
        .map(|p| (p.user_id, p.views, p.prev_views))
        .collect();
    people.sort();
    (found.views, found.errors, people)
}

/// What every reader must say: Ada's and the crew member's use, and nothing of
/// the monitor's.
fn assert_the_monitor_is_nobody(world: &World, got: &Answers) {
    assert_eq!(got.used.views, 3, "Ada's two views and the crew member's");
    assert_eq!(got.used.unique_users, 2);
    assert_eq!(got.used.events, 1, "Ada's export, not the monitor's errors");
    let last = got.used.last_viewed_at.map(|t| t.with_timezone(&Utc));
    assert_eq!(last, Some(world.last_real_view));
    assert_eq!(got.watched.views, 0);
    assert_eq!(got.watched.unique_users, 0);
    assert_eq!(
        got.watched.last_viewed_at, None,
        "only the monitor opened it"
    );
    let mut people = vec![(world.ada, 2), (world.crew, 1)];
    people.sort();
    assert_eq!(
        got.visitors, people,
        "a crew member named service:… still counts"
    );
    assert_eq!(got.events, vec![("export-clicked".to_string(), 1)]);
    assert_eq!(got.errors_seen, 0);
    let last_views = vec![(world.used, world.last_real_view, Some(world.last_real_view))];
    assert_eq!(got.last_views, last_views, "app B has no view by anyone");
    let mut viewers = vec![(world.used, world.ada, 2), (world.used, world.crew, 1)];
    viewers.sort();
    assert_eq!(got.viewers, viewers);
    assert!(got.viewers.iter().all(|v| v.1 != world.monitor));
    assert_the_report_leaves_the_monitor_out(world, got);
}

fn assert_the_report_leaves_the_monitor_out(world: &World, got: &Answers) {
    let (views, errors, people) = &got.report;
    assert_eq!(views.len(), 1, "app B was only ever opened by the monitor");
    let a = &views[0];
    assert_eq!(a.app_id, world.used);
    assert_eq!((a.views, a.people, a.sessions), (3, 2, 3));
    assert_eq!((a.prev_views, a.prev_people, a.prev_sessions), (1, 1, 1));
    assert!(
        errors.is_empty(),
        "the monitor's errors are not the app's users'"
    );
    let mut want = vec![(world.ada, 2, 1), (world.crew, 1, 0)];
    want.sort();
    assert_eq!(people, &want);
    assert_eq!(
        got.seen_before,
        vec![world.used],
        "Ada opened A before; only the monitor B"
    );
}

#[tokio::test]
async fn no_usage_read_counts_a_service_principal_in_either_store() {
    let Some(db) = crate::test_support::test_db().await else {
        eprintln!("{}", oxy_test_utils::db::SKIP_MSG);
        return;
    };
    let world = world(db).await;
    let fake = FakeAirhouse::new();
    fake.with_airhouse(world.workspace_id);

    let from_postgres = answers(&world, &fake).await;
    assert_eq!(fake.queries(), 0, "Postgres answered");
    assert_the_monitor_is_nobody(&world, &from_postgres);

    crate::usage_backfill::run_with(&world.db, fake.as_ref(), world.workspace_id, BUDGET, 5)
        .await
        .expect("a backfill pass");
    let from_airhouse = answers(&world, &fake).await;
    assert!(fake.queries() >= 9, "Airhouse answered every read");
    assert_the_monitor_is_nobody(&world, &from_airhouse);
    assert_eq!(from_airhouse, from_postgres);
}

#[tokio::test]
async fn the_rule_names_service_principals_and_no_person() {
    let Some(db) = crate::test_support::test_db().await else {
        eprintln!("{}", oxy_test_utils::db::SKIP_MSG);
        return;
    };
    let world = world(db).await;
    let person_named_service = seed_user(
        &world.db,
        "service:not-really",
        Some(format!("not-really-{}@example.com", world.used)),
    )
    .await;
    let ids = service_user_ids(&world.db).await.expect("the rule");
    assert!(ids.contains(&world.monitor));
    for (who, id) in [
        ("a person", world.ada),
        ("an enrolled crew member", world.crew),
        ("a person with an email", person_named_service),
    ] {
        assert!(!ids.contains(&id), "{who} is not a service principal");
    }
}
