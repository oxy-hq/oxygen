//! Usage tracking captures **who** and **in what capacity**, with no help from
//! the app's own code.
//!
//! `custom_app_access_control.rs` covers who is *allowed* in. This covers what
//! gets written down when they arrive. Two properties are worth a database:
//!
//! - **Roles are snapshotted at view time**, and the app and org roles are
//!   recorded separately because they routinely disagree. A log that resolved
//!   roles at read time would rewrite its own history every time somebody was
//!   promoted.
//! - **The roll-up reports the latest *recorded* role.** `NULL` in these columns
//!   means "not recorded" — a row predating the columns, or a lookup that failed
//!   — and must not blank out a visitor whose role is perfectly well known.
//!
//! Both go through the real recorder and the real query rather than asserting on
//! hand-written SQL, because the thing that would actually break is the wiring:
//! `record_view` resolving no role, or the roll-up picking the wrong one.

use crate::common::test_db;
use chrono::Utc;
use entity::{
    app_members, apps, custom_app_event, custom_app_view_event, org_members, org_members::OrgRole,
    organizations, users, workspaces,
};
use oxy_api_custom_apps::admin::apps::activity::{VisitorsQuery, get_summary, get_visitors};
use oxy_api_custom_apps::custom_apps_tracking::{Viewer, queue_event, record_view};
use oxy_api_custom_apps::custom_apps_usage_airhouse::{
    self as airhouse_sink, SinkError, UsageFact, UsageSink,
};
use oxy_api_custom_apps::custom_apps_usage_queue as usage_queue;
use sea_orm::{ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, QueryFilter};
use sea_orm::{EntityTrait, QueryOrder};
use std::sync::Arc;
use uuid::Uuid;

// ── Seeding ─────────────────────────────────────────────────────────────────

/// Production's usage sink, which here, with no token broker, reaches no
/// Airhouse: the sink every read below takes when the test gives it no fake.
fn no_airhouse() -> Arc<dyn UsageSink> {
    Arc::new(oxy_api_custom_apps::usage::airhouse_usage_sink::AirhouseUsageSink::default())
}

/// The viewer a recorded view is for, with the server's enforcer.
fn viewer(user_id: Uuid, email: &str) -> Viewer {
    Viewer {
        user_id,
        email: Some(email.to_string()),
        authz: oxy_access::enforcer(),
    }
}

async fn seed_user(conn: &DatabaseConnection) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let email = format!("activity-{id}@example.com");
    users::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(Some(email.clone())),
        name: ActiveValue::Set("Activity Test".into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(true),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed user");
    (id, email)
}

async fn seed_org(conn: &DatabaseConnection) -> Uuid {
    let id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(id),
        name: ActiveValue::Set("Activity Org".into()),
        slug: ActiveValue::Set(format!("activity-org-{id}")),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed org");
    id
}

/// An app of its own workspace in `org_id`.
///
/// **A workspace each, which the table forbids** (`uq_workspaces_org_id`): the
/// decision under test is workspace-keyed — an event may name only an app of
/// the sender's workspace — so two apps of one org in one workspace is the one
/// shape that cannot show it (`NotYours` never happens). With an org holding one
/// workspace those two apps are two orgs' in production; here the state is made
/// instead, so each case keeps the sharper form (see
/// `allow_several_workspaces_per_org`).
async fn seed_app(conn: &DatabaseConnection, org_id: Uuid) -> apps::Model {
    crate::common::allow_several_workspaces_per_org(conn).await;
    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: ActiveValue::Set(workspace_id),
        name: ActiveValue::Set("Activity Workspace".into()),
        org_id: ActiveValue::Set(Some(org_id)),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed workspace");

    let id = Uuid::new_v4();
    apps::ActiveModel {
        id: ActiveValue::Set(id),
        slug: ActiveValue::Set(format!("activity-app-{id}")),
        name: ActiveValue::Set("Activity App".into()),
        org_id: ActiveValue::Set(org_id),
        project_id: ActiveValue::Set(workspace_id),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("activity/test".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(serde_json::json!({})),
        published_at: ActiveValue::Set(Some(Utc::now().into())),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed app")
}

/// Write a view row straight to the table, bypassing the recorder — for
/// asserting on how the roll-up *reads* history, including history the recorder
/// can no longer produce (pre-column `NULL`s).
#[allow(clippy::too_many_arguments)]
async fn insert_view(
    conn: &DatabaseConnection,
    app_id: Uuid,
    user_id: Uuid,
    user_email: &str,
    minutes_ago: i64,
    app_role: Option<&str>,
    org_role: Option<&str>,
) {
    custom_app_view_event::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(app_id),
        user_id: ActiveValue::Set(user_id),
        user_email: ActiveValue::Set(user_email.to_string()),
        session_id: ActiveValue::Set(Uuid::new_v4()),
        viewed_at: ActiveValue::Set(
            (Utc::now() - chrono::Duration::minutes(minutes_ago)).fixed_offset(),
        ),
        referrer: ActiveValue::Set(None),
        user_agent_class: ActiveValue::Set("browser".into()),
        source: ActiveValue::Set("subpath".into()),
        app_role: ActiveValue::Set(app_role.map(str::to_string)),
        org_role: ActiveValue::Set(org_role.map(str::to_string)),
        environment: ActiveValue::Set("production".into()),
    }
    .insert(conn)
    .await
    .expect("insert view");
}

// ── Tests ───────────────────────────────────────────────────────────────────

/// The recorder resolves both roles itself. Nothing in the app's bundle asked
/// for this, and nothing could have supplied it — that is the point: an
/// uninstrumented app still produces a complete usage trail.
///
/// The seeded principal is a plain **org member** holding an **app admin** row,
/// so the two columns must disagree. That combination is not exotic — it is the
/// whole reason per-app admin exists (name an app's administrator without
/// handing them org-Admin, which also carries billing and member management) —
/// and it is exactly what a single collapsed "role" column would destroy.
#[tokio::test]
async fn recording_a_view_snapshots_app_and_org_role_separately() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let app = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    seed_member(&conn, org, user, OrgRole::Member).await;

    app_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(app.id),
        user_id: ActiveValue::Set(user),
        role: ActiveValue::Set(app_members::ROLE_ADMIN.into()),
        created_by: ActiveValue::Set(None),
        ..Default::default()
    }
    .insert(&conn)
    .await
    .expect("seed app admin grant");

    record_view(
        app.clone(),
        viewer(user, &email),
        Uuid::new_v4(),
        None,
        "browser".into(),
        "subpath".into(),
        "production".into(),
    );
    usage_queue::flush().await;

    let row = custom_app_view_event::Entity::find()
        .filter(custom_app_view_event::Column::AppId.eq(app.id))
        .one(&conn)
        .await
        .expect("query view")
        .expect("the recorder must have written a row");

    assert_eq!(row.user_email, email);
    assert_eq!(
        row.app_role.as_deref(),
        Some("admin"),
        "an app_members admin row is app-admin, and the log must say so"
    );
    assert_eq!(
        row.org_role.as_deref(),
        Some("member"),
        "org standing is NOT app standing — collapsing these would lose the distinction"
    );
}

/// A view by someone with no app grant and no org membership records neither
/// role rather than inventing one.
///
/// This is the fail-closed direction that matters. The recorder runs
/// best-effort inside a spawn, and every failure path returns `None`; a bug that
/// defaulted to `"admin"` instead would put a false privilege claim in what an
/// operator reads as an audit trail.
#[tokio::test]
async fn a_view_with_no_standing_records_no_role_rather_than_a_default() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let app = seed_app(&conn, org).await;
    let (stranger, email) = seed_user(&conn).await;

    record_view(
        app.clone(),
        viewer(stranger, &email),
        Uuid::new_v4(),
        None,
        "browser".into(),
        "subpath".into(),
        "production".into(),
    );
    usage_queue::flush().await;

    let row = custom_app_view_event::Entity::find()
        .filter(custom_app_view_event::Column::AppId.eq(app.id))
        .one(&conn)
        .await
        .expect("query view")
        .expect("a view is still recorded — tracking is not an access gate");

    assert_eq!(row.app_role, None);
    assert_eq!(row.org_role, None);
}

/// The visitors roll-up reports the latest role it actually has, not whatever
/// sits on the newest row.
///
/// The newest view here carries `NULL` — the shape produced by a failed lookup,
/// and by every row written before the columns existed. Reading that as the
/// answer would show "—" for a visitor whose role is recorded twice over, and
/// would make the whole column read as broken for the first 90 days after
/// rollout, while pre-existing rows aged out.
#[tokio::test]
async fn the_visitor_rollup_reports_the_latest_recorded_role_not_the_latest_row() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let app = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    seed_member(&conn, org, user, OrgRole::Admin).await;

    insert_view(
        &conn,
        app.id,
        user,
        &email,
        180,
        Some("member"),
        Some("member"),
    )
    .await;
    insert_view(
        &conn,
        app.id,
        user,
        &email,
        60,
        Some("admin"),
        Some("admin"),
    )
    .await;
    insert_view(&conn, app.id, user, &email, 1, None, None).await;

    let visitors = get_visitors(
        axum::extract::State(no_airhouse()),
        axum::extract::Path(app.id),
        axum::extract::Query(VisitorsQuery { days: 7, limit: 50 }),
    )
    .await
    .expect("visitors query")
    .0;

    let row = visitors
        .rows
        .iter()
        .find(|r| r.user_id == user)
        .expect("the visitor must appear");
    assert_eq!(row.views, 3);
    assert_eq!(
        row.app_role.as_deref(),
        Some("admin"),
        "the most recent RECORDED role, not the NULL on the newest row"
    );
    assert_eq!(row.org_role.as_deref(), Some("admin"));
}

/// A visitor whose every view predates role capture reads as unknown, and the
/// roll-up still counts them.
///
/// Retention is 90 days, so for one quarter after rollout the table holds both
/// shapes. The failure to avoid is the migration boundary swallowing visitors
/// entirely — an inner join, a `WHERE app_role IS NOT NULL`, a filter that looked
/// harmless.
#[tokio::test]
async fn visitors_from_before_role_capture_still_appear_with_no_role() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let app = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    seed_member(&conn, org, user, OrgRole::Member).await;

    insert_view(&conn, app.id, user, &email, 120, None, None).await;
    insert_view(&conn, app.id, user, &email, 30, None, None).await;

    let visitors = get_visitors(
        axum::extract::State(no_airhouse()),
        axum::extract::Path(app.id),
        axum::extract::Query(VisitorsQuery { days: 7, limit: 50 }),
    )
    .await
    .expect("visitors query")
    .0;

    let row = visitors
        .rows
        .iter()
        .find(|r| r.user_id == user)
        .expect("a pre-capture visitor must still be listed");
    assert_eq!(row.views, 2);
    assert_eq!(row.app_role, None);
    assert_eq!(row.org_role, None);
}

async fn seed_member(conn: &DatabaseConnection, org_id: Uuid, user_id: Uuid, role: OrgRole) {
    org_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: ActiveValue::Set(org_id),
        user_id: ActiveValue::Set(user_id),
        role: ActiveValue::Set(role),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed org member");
}

/// Ordering helper kept honest: `insert_view` stamps `viewed_at` relative to
/// now, so "latest" in the assertions above is a real timestamp ordering rather
/// than insertion order.
#[tokio::test]
async fn inserted_views_are_ordered_by_their_stamped_time() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let app = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;

    insert_view(&conn, app.id, user, &email, 180, Some("member"), None).await;
    insert_view(&conn, app.id, user, &email, 1, Some("admin"), None).await;

    let newest = custom_app_view_event::Entity::find()
        .filter(custom_app_view_event::Column::AppId.eq(app.id))
        .order_by_desc(custom_app_view_event::Column::ViewedAt)
        .one(&conn)
        .await
        .expect("query")
        .expect("row");
    assert_eq!(newest.app_role.as_deref(), Some("admin"));
}

/// An event names only an app its sender can open.
///
/// The route is keyed by workspace; the body may name the app. A name is
/// honoured when the app is published from this workspace AND the sender passes
/// the same per-app gate the shell and every function invoke run — so a
/// restricted app cannot be written to, or probed for, by naming it from a
/// workspace it shares. Without a name, only a workspace's one app is named.
#[tokio::test]
async fn an_event_names_only_an_app_its_sender_can_open() {
    use oxy_server::custom_apps_launcher_door::custom_apps_activity::{
        EventAppRefusal, resolve_event_app,
    };

    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let (member, member_email) = seed_user(&conn).await;
    seed_member(&conn, org, member, OrgRole::Member).await;

    // `open` and `restricted` share a workspace; `elsewhere` has its own.
    let open = seed_app(&conn, org).await;
    let restricted_id = Uuid::new_v4();
    let restricted = apps::ActiveModel {
        id: ActiveValue::Set(restricted_id),
        slug: ActiveValue::Set(format!("restricted-{restricted_id}")),
        name: ActiveValue::Set("Restricted App".into()),
        org_id: ActiveValue::Set(org),
        project_id: ActiveValue::Set(open.project_id),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("activity/test".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(serde_json::json!({})),
        visibility: ActiveValue::Set("members".into()),
        published_at: ActiveValue::Set(Some(Utc::now().into())),
        ..Default::default()
    }
    .insert(&conn)
    .await
    .expect("seed restricted app");
    let elsewhere = seed_app(&conn, org).await;

    let caller = oxy_access::Caller::without_credential(member, &member_email);
    let resolve = |app_id: Option<Uuid>| resolve_event_app(&conn, open.project_id, &caller, app_id);

    // Named, published here, org-visible: the member can open it, so it is named.
    assert_eq!(resolve(Some(open.id)).await.map(|a| a.id), Ok(open.id));
    // Named, published here, restricted, no grant: not theirs — and not a
    // different answer from "not here", so the app is not probeable by name.
    assert_eq!(
        resolve(Some(restricted.id)).await.map(|a| a.id),
        Err(EventAppRefusal::NotYours)
    );
    // Named, another workspace's app: not theirs either.
    assert_eq!(
        resolve(Some(elsewhere.id)).await.map(|a| a.id),
        Err(EventAppRefusal::NotYours)
    );
    // Unnamed, in a workspace with two apps: refused, never written to
    // whichever sorts first.
    assert_eq!(
        resolve(None).await.map(|a| a.id),
        Err(EventAppRefusal::Ambiguous)
    );
    // Unnamed, in a workspace with one app the sender can open: that app.
    assert_eq!(
        resolve_event_app(&conn, elsewhere.project_id, &caller, None)
            .await
            .map(|a| a.id),
        Ok(elsewhere.id)
    );
    // Unnamed, in a workspace that published nothing.
    assert_eq!(
        resolve_event_app(&conn, Uuid::new_v4(), &caller, None)
            .await
            .map(|a| a.id),
        Err(EventAppRefusal::NoneInWorkspace)
    );
}

/// Design §3.4: the Activity tab counts production only. A staff member
/// opening an app's staging host is release testing, not an app user, and
/// must not show up in the numbers the customer is shown.
#[tokio::test]
async fn a_staging_view_is_not_app_activity() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let app = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    seed_member(&conn, org, user, OrgRole::Member).await;

    insert_view(&conn, app.id, user, &email, 30, None, None).await;
    record_view(
        app.clone(),
        viewer(user, &email),
        Uuid::new_v4(),
        None,
        "browser".into(),
        "subdomain".into(),
        "staging".into(),
    );
    usage_queue::flush().await;

    let visitors = get_visitors(
        axum::extract::State(no_airhouse()),
        axum::extract::Path(app.id),
        axum::extract::Query(VisitorsQuery { days: 7, limit: 50 }),
    )
    .await
    .expect("visitors query")
    .0;
    let row = visitors
        .rows
        .iter()
        .find(|r| r.user_id == user)
        .expect("the production visitor appears");
    assert_eq!(row.views, 1, "the staging view is not counted");

    let summary = get_summary(
        axum::extract::State(no_airhouse()),
        axum::extract::Path(app.id),
    )
    .await
    .expect("summary query")
    .0;
    assert_eq!(summary.total_views_7d, 1);
    assert_eq!(summary.unique_users_7d, 1);
}

/// The usage queue writes what the request path handed it, with the
/// navigation's own timestamp, in batches — and a bad row costs only itself.
///
/// One flush takes a view, two beacon events and one event the validator
/// rejects (an uppercase name, which `queue_event` accepts and the drain
/// refuses). The good rows must land with their fields intact; the rejected one
/// must not take its neighbours down with it.
#[tokio::test]
async fn a_queued_batch_writes_the_good_rows_and_only_those() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let app = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    let session = Uuid::new_v4();

    let navigated_at = Utc::now();
    record_view(
        app.clone(),
        viewer(user, &email),
        session,
        None,
        "browser".into(),
        "subpath".into(),
        "production".into(),
    );
    for name in ["oxy-pageview", "Not-A-Valid-Name", "oxy-web-vitals"] {
        queue_event(
            app.id,
            user,
            email.clone(),
            session,
            name.into(),
            serde_json::json!({ "path": "/orders" }),
            "production".into(),
        );
    }
    // A moment passes between the navigation and the write.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    usage_queue::flush().await;

    let views = custom_app_view_event::Entity::find()
        .filter(custom_app_view_event::Column::AppId.eq(app.id))
        .all(&conn)
        .await
        .expect("query views");
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].session_id, session);
    assert!(
        views[0].viewed_at.with_timezone(&Utc) < navigated_at + chrono::Duration::milliseconds(50),
        "viewed_at must be the navigation's time, not the drain's"
    );

    let mut names: Vec<String> = custom_app_event::Entity::find()
        .filter(custom_app_event::Column::AppId.eq(app.id))
        .all(&conn)
        .await
        .expect("query events")
        .into_iter()
        .map(|e| e.event_name)
        .collect();
    names.sort();
    assert_eq!(names, ["oxy-pageview", "oxy-web-vitals"]);
}

/// The fallback that keeps one doomed row from sinking a whole batch.
///
/// An app deleted between the navigation and the drain makes the multi-row
/// insert fail on the foreign key. That is the branch under test: the batch
/// insert *itself* errors (unlike a rejected event, which never reaches it), and
/// the drain must retry row by row so the other app's rows — another tenant's —
/// still land, and count the row it could not write.
#[tokio::test]
async fn a_batch_insert_that_fails_falls_back_to_row_by_row() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let doomed = seed_app(&conn, org).await;
    let survivor = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    let session = Uuid::new_v4();
    // Read before queueing: another test's flush may write these jobs first, and
    // the counter is process-wide, so the assertion below is a floor.
    let lost_before = usage_queue::lost_total();

    for app in [&doomed, &survivor] {
        record_view(
            app.clone(),
            viewer(user, &email),
            session,
            None,
            "browser".into(),
            "subpath".into(),
            "production".into(),
        );
        queue_event(
            app.id,
            user,
            email.clone(),
            session,
            "oxy-pageview".into(),
            serde_json::json!({ "path": "/orders" }),
            "production".into(),
        );
    }
    apps::Entity::delete_by_id(doomed.id)
        .exec(&conn)
        .await
        .expect("delete app");

    usage_queue::flush().await;

    let views = custom_app_view_event::Entity::find()
        .filter(custom_app_view_event::Column::AppId.eq(survivor.id))
        .all(&conn)
        .await
        .expect("query views");
    assert_eq!(views.len(), 1, "the surviving app's view must still land");
    let events = custom_app_event::Entity::find()
        .filter(custom_app_event::Column::AppId.eq(survivor.id))
        .all(&conn)
        .await
        .expect("query events");
    assert_eq!(events.len(), 1, "the surviving app's event must still land");

    let doomed_rows = custom_app_view_event::Entity::find()
        .filter(custom_app_view_event::Column::AppId.eq(doomed.id))
        .all(&conn)
        .await
        .expect("query views");
    assert!(doomed_rows.is_empty());
    assert!(
        usage_queue::lost_total() >= lost_before + 2,
        "the view and the event for the deleted app are counted as lost"
    );
}

// ── Airhouse sink ───────────────────────────────────────────────────────────

/// A sink that records what it is handed. Workspaces in `unreachable` answer as
/// an Airhouse that cannot be reached; workspaces in `unconfigured` as one that
/// does not exist. Keyed by workspace so a test only controls its own rows: the
/// sink and the queue are process-wide.
#[derive(Default)]
struct RecordingSink {
    calls: std::sync::Mutex<Vec<(Uuid, Vec<UsageFact>)>>,
    unreachable: std::collections::HashSet<Uuid>,
    unconfigured: std::collections::HashSet<Uuid>,
}

impl RecordingSink {
    fn facts_for(&self, workspace_id: Uuid) -> Vec<UsageFact> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(w, _)| *w == workspace_id)
            .flat_map(|(_, facts)| facts.clone())
            .collect()
    }
}

#[async_trait::async_trait]
impl UsageSink for RecordingSink {
    fn enabled(&self) -> bool {
        true
    }

    async fn append(
        &self,
        _db: &DatabaseConnection,
        workspace_id: Uuid,
        facts: &[UsageFact],
    ) -> Result<(), SinkError> {
        if self.unconfigured.contains(&workspace_id) {
            return Err(SinkError::NotConfigured);
        }
        if self.unreachable.contains(&workspace_id) {
            return Err(SinkError::Failed("connection refused".into()));
        }
        self.calls
            .lock()
            .unwrap()
            .push((workspace_id, facts.to_vec()));
        Ok(())
    }
}

/// One flush writes the Postgres rows and then appends the same facts, with the
/// same ids, to the owning workspace's Airhouse.
///
/// The ids matter: they are the idempotency key in Airhouse, and what lets a
/// reader line a fact up with the Postgres row the Activity tab shows.
#[tokio::test]
async fn a_flushed_batch_lands_in_postgres_and_in_the_workspace_airhouse() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let app = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    let session = Uuid::new_v4();
    let sink = Arc::new(RecordingSink::default());
    let usage_sink: Arc<dyn UsageSink> = sink.clone();

    record_view(
        app.clone(),
        viewer(user, &email),
        session,
        Some("/orders".into()),
        "browser".into(),
        "subpath".into(),
        "production".into(),
    );
    for name in ["oxy-pageview", "oxy-web-vitals"] {
        queue_event(
            app.id,
            user,
            email.clone(),
            session,
            name.into(),
            serde_json::json!({ "path": "/orders" }),
            "production".into(),
        );
    }
    usage_queue::flush_with(&usage_sink).await;

    let views = custom_app_view_event::Entity::find()
        .filter(custom_app_view_event::Column::AppId.eq(app.id))
        .all(&conn)
        .await
        .expect("query views");
    let events = custom_app_event::Entity::find()
        .filter(custom_app_event::Column::AppId.eq(app.id))
        .all(&conn)
        .await
        .expect("query events");
    assert_eq!((views.len(), events.len()), (1, 2));

    let facts = sink.facts_for(app.project_id);
    let mut fact_ids: Vec<Uuid> = facts.iter().map(|f| f.event_id).collect();
    let mut row_ids: Vec<Uuid> = views
        .iter()
        .map(|v| v.id)
        .chain(events.iter().map(|e| e.id))
        .collect();
    fact_ids.sort();
    row_ids.sort();
    assert_eq!(fact_ids, row_ids, "a fact carries its Postgres row's id");
    assert!(facts.iter().all(|f| f.org_id == org && f.app_id == app.id));
    assert_eq!(facts.iter().filter(|f| f.kind == "view").count(), 1);
    let view_fact = facts.iter().find(|f| f.kind == "view").unwrap();
    assert_eq!(view_fact.user_email, email);
    assert_eq!(view_fact.referrer.as_deref(), Some("/orders"));
    // Postgres keeps microseconds; the fact carries the navigation's own
    // nanosecond clock reading on Linux, so compare both at microseconds.
    use chrono::SubsecRound;
    assert_eq!(
        view_fact.occurred_at.trunc_subsecs(6),
        views[0].viewed_at.with_timezone(&Utc).trunc_subsecs(6)
    );
}

/// An Airhouse that cannot be reached must not cost a single Postgres row, and
/// an org with no Airhouse at all is not an error. Both share one batch with a
/// healthy workspace, which must still be appended.
#[tokio::test]
async fn an_airhouse_failure_leaves_the_postgres_rows_intact() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let down = seed_app(&conn, org).await;
    let none = seed_app(&conn, org).await;
    let healthy = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    let session = Uuid::new_v4();
    let sink = Arc::new(RecordingSink {
        unreachable: [down.project_id].into(),
        unconfigured: [none.project_id].into(),
        ..Default::default()
    });
    let usage_sink: Arc<dyn UsageSink> = sink.clone();
    let failed_before = airhouse_sink::failed_total();

    for app in [&down, &none, &healthy] {
        record_view(
            app.clone(),
            viewer(user, &email),
            session,
            None,
            "browser".into(),
            "subpath".into(),
            "production".into(),
        );
        queue_event(
            app.id,
            user,
            email.clone(),
            session,
            "oxy-pageview".into(),
            serde_json::json!({ "path": "/" }),
            "production".into(),
        );
    }
    usage_queue::flush_with(&usage_sink).await;

    for app in [&down, &none, &healthy] {
        let views = custom_app_view_event::Entity::find()
            .filter(custom_app_view_event::Column::AppId.eq(app.id))
            .all(&conn)
            .await
            .expect("query views");
        let events = custom_app_event::Entity::find()
            .filter(custom_app_event::Column::AppId.eq(app.id))
            .all(&conn)
            .await
            .expect("query events");
        assert_eq!(
            (views.len(), events.len()),
            (1, 1),
            "Postgres keeps both rows whatever Airhouse did"
        );
    }
    assert!(sink.facts_for(down.project_id).is_empty());
    assert!(sink.facts_for(none.project_id).is_empty());
    assert_eq!(sink.facts_for(healthy.project_id).len(), 2);
    assert!(
        airhouse_sink::failed_total() >= failed_before + 2,
        "the unreachable workspace's two facts are counted; the unconfigured one's are not"
    );
}

/// A view Postgres refuses (the app was deleted after the navigation, so the
/// foreign key fails) must not reach Airhouse: the `ON DELETE CASCADE` that
/// erases the viewer's email from Postgres has no counterpart there.
#[tokio::test]
async fn a_view_postgres_refused_is_not_appended_to_airhouse() {
    let conn = test_db().await;
    let org = seed_org(&conn).await;
    let doomed = seed_app(&conn, org).await;
    let survivor = seed_app(&conn, org).await;
    let (user, email) = seed_user(&conn).await;
    let session = Uuid::new_v4();
    let sink = Arc::new(RecordingSink::default());
    let usage_sink: Arc<dyn UsageSink> = sink.clone();

    for app in [&doomed, &survivor] {
        record_view(
            app.clone(),
            viewer(user, &email),
            session,
            None,
            "browser".into(),
            "subpath".into(),
            "production".into(),
        );
    }
    apps::Entity::delete_by_id(doomed.id)
        .exec(&conn)
        .await
        .expect("delete app");
    usage_queue::flush_with(&usage_sink).await;

    assert!(
        sink.facts_for(doomed.project_id).is_empty(),
        "the refused view stays out of Airhouse"
    );
    assert_eq!(sink.facts_for(survivor.project_id).len(), 1);
}
