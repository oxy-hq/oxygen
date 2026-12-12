//! The read plane's fan-out across processes, on the test's own database: an
//! invalidation `NOTIFY`d once reaches every process's listener once, only a
//! project with a `readOnly` function in an org the `fn_read_plane` flag serves
//! sends one, an oversized one arrives as its project, a dropped listener
//! detaches then attaches and every stream says `reset`, `__oxy/fn-events`
//! tells an app its own tags behind its gate and is not found while its org's
//! flag is off, and the lake sweep announces an app's tables and never the
//! platform's, for a flagged org alone.
//!
//! A process is a listener here: `listener::spawn` runs one with a sink of
//! the test's own, as another replica would; `listener::install` runs this
//! process's, which the cache and the streams read.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, BodyDataStream};
use axum::http::{Request, StatusCode};
use axum::routing::any;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use oxy_airconductor::router::TlsVerification;
use oxy_custom_apps::planes::read_plane_notify::{PgNotifyInvalidator, notify, read_only_projects};
use oxy_custom_apps_data::events::table::{ChangePage, Changed};
use oxy_custom_apps_data::events::table_reader::{Columns, ReadError, SnapshotRange, TableReader};
use oxy_custom_apps_data::read_plane_tag::{dep_tag, tag_key};
use oxy_platform::db::{SslMode, listener_factory_from_env, listener_ssl_mode_from_env};
use oxy_server::custom_apps_data_door::app_events::table_watch::reader;
use oxy_server::custom_apps_functions_door::custom_apps_functions::read_plane::lake_sweep;
use oxy_server::custom_apps_serve_door::serve as custom_apps_serve;
use oxy_server::custom_apps_serve_door::serve::fn_events::listener::{self, Signal};
use oxy_server::custom_apps_serve_door::serve::fn_events::stream::{FnEvents, Out, Target};
use oxy_shared::feature_flags::{FN_READ_PLANE, FeatureFlags, FlagScope};
use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, RelationInvalidator, RelationKey, Scope,
};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

use crate::common::{APP_SLUG, test_db};
use crate::custom_app_platform_runtime::{base, get, seeded_local_member};

/// Long enough for anything that is coming.
const WITHIN: Duration = Duration::from_secs(10);
/// Long enough to say "nothing came".
const QUIET: Duration = Duration::from_millis(500);

fn verification() -> TlsVerification {
    match listener_ssl_mode_from_env().expect("the pool's ssl mode") {
        SslMode::Require => TlsVerification::RequireNoVerify,
        SslMode::VerifyFull => TlsVerification::VerifyFull,
    }
}

/// What `custom_apps_seams` does at boot, against the test database.
pub(crate) fn install_process_listener() {
    let factory = listener_factory_from_env().expect("the listener's connection factory");
    listener::install(
        factory,
        verification(),
        CancellationToken::new(),
        std::sync::Arc::new(
            oxy_server::custom_apps_functions_door::custom_apps_functions::read_plane::ProcessReadPlaneCache,
        ),
    );
}

/// The read plane on for the orgs listed and off for every other, as org
/// overrides of `fn_read_plane` would serve it.
struct Serving(Vec<Uuid>);

impl FeatureFlags for Serving {
    fn enabled(&self, key: &'static str, scope: FlagScope) -> bool {
        key == FN_READ_PLANE && matches!(scope, FlagScope::Org(org) if self.0.contains(&org))
    }
    fn rollout_on(&self, _flag: &'static str) -> bool {
        false
    }
}

fn serving(orgs: &[Uuid]) -> &'static Serving {
    Box::leak(Box::new(Serving(orgs.to_vec())))
}

/// Serve `fn_read_plane` to `org`, as an admin's org override does, and load
/// this process's flag cache from the test's database, as `serve` loads it.
async fn serve_read_plane(db: &DatabaseConnection, org: Uuid) {
    use entity::feature_flag;
    use sea_orm::{EntityTrait, Set, sea_query::OnConflict};
    let mut orgs = serde_json::Map::new();
    orgs.insert(org.to_string(), json!("serve"));
    let row = feature_flag::ActiveModel {
        key: Set(FN_READ_PLANE.to_string()),
        // The registry default; the kill switch is in the document.
        enabled: Set(false),
        updated_at: Set(Utc::now().fixed_offset()),
        targeting: Set(Some(json!({
            "enabled": true,
            "orgs": orgs,
            "fallthrough": { "type": "variant", "variant": "off" },
        }))),
    };
    feature_flag::Entity::insert(row)
        .on_conflict(
            OnConflict::column(feature_flag::Column::Key)
                .update_columns([
                    feature_flag::Column::Targeting,
                    feature_flag::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec(db)
        .await
        .expect("write the fn_read_plane override");
    oxy_feature_flags::cache::load_once(crate::oltp_changes_fixture::flag_db(db))
        .await
        .expect("load the flag cache");
}

/// One more process's listener, and what it signals.
struct Heard {
    rx: mpsc::UnboundedReceiver<Signal>,
    shutdown: CancellationToken,
}

impl Heard {
    /// A listener, once attached.
    async fn start() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();
        let factory = listener_factory_from_env().expect("the listener's connection factory");
        listener::spawn(
            factory,
            verification(),
            shutdown.clone(),
            Arc::new(move |signal| {
                let _ = tx.send(signal);
            }),
        );
        let mut heard = Self { rx, shutdown };
        assert_eq!(heard.next().await, Signal::Attached);
        heard
    }

    async fn next(&mut self) -> Signal {
        timeout(WITHIN, self.rx.recv())
            .await
            .expect("a signal in time")
            .expect("the listener is running")
    }

    async fn quiet(&mut self) -> bool {
        timeout(QUIET, self.rx.recv()).await.is_err()
    }
}

impl Drop for Heard {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

fn invalidation(project_id: Uuid, scope: Scope) -> Invalidation {
    Invalidation {
        v: INVALIDATION_VERSION,
        project_id,
        source: "function".into(),
        scope,
    }
}

fn orders() -> RelationKey {
    RelationKey::new(Plane::Oltp, "production", Some("app"), Some("orders"))
}

/// The seeded starter app in `local`, which the guest may open.
struct Seeded {
    db: DatabaseConnection,
    app_id: Uuid,
    org_id: Uuid,
    project_id: Uuid,
    build_id: Uuid,
}

async fn seeded() -> Seeded {
    let db = seeded_local_member().await;
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT a.id, a.org_id, a.project_id, e.build_id FROM apps a \
             JOIN organizations o ON o.id = a.org_id \
             JOIN app_environments e ON e.app_id = a.id AND e.kind = 'production' \
             WHERE o.slug = 'local' AND a.slug = $1",
            [APP_SLUG.into()],
        ))
        .await
        .expect("read the seeded app")
        .expect("the seeded app serves production");
    let id = |col: &str| row.try_get::<Uuid>("", col).expect(col);
    Seeded {
        app_id: id("id"),
        org_id: id("org_id"),
        project_id: id("project_id"),
        build_id: id("build_id"),
        db,
    }
}

/// A function in the app's production build, declared by `manifest`.
async fn declare(s: &Seeded, manifest: Value) {
    s.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO app_functions (id, app_id, build_id, name, manifest_json, artifact_key, created_at) \
         VALUES ($1, $2, $3, 'fanout_probe', CAST($4 AS jsonb), 'fanout_probe.js', now())",
        [
            Uuid::new_v4().into(),
            s.app_id.into(),
            s.build_id.into(),
            manifest.to_string().into(),
        ],
    ))
    .await
    .expect("declare the function");
}

/// Drop every read plane listener's connection to this database, as a
/// failover would. Answers how many it dropped.
async fn drop_listeners(db: &DatabaseConnection) -> usize {
    db.query_all_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = current_database() AND pid <> pg_backend_pid() \
           AND query = 'LISTEN oxy_fn_read_plane'",
    ))
    .await
    .expect("terminate the listeners")
    .len()
}

/// Two processes each hear one `NOTIFY` once, as it was sent.
#[tokio::test]
async fn one_notify_reaches_every_listener_once() {
    let db = test_db().await;
    let (mut a, mut b) = (Heard::start().await, Heard::start().await);
    let i = invalidation(Uuid::new_v4(), Scope::Relations(vec![orders()]));
    notify(&db, &i).await.expect("notify");
    for heard in [&mut a, &mut b] {
        assert_eq!(heard.next().await, Signal::Invalidation(i.clone()));
        assert!(heard.quiet().await, "heard twice");
    }
}

/// A project sends only once a production or staging build declares a
/// `readOnly` function and its org's `fn_read_plane` is on; another project
/// stays gated.
#[tokio::test]
async fn only_a_project_with_a_read_only_function_sends() {
    let s = seeded().await;
    let flagged = serving(&[s.org_id]);
    let mut heard = Heard::start().await;
    let i = invalidation(s.project_id, Scope::Relations(vec![orders()]));
    let sent = PgNotifyInvalidator::new(s.db.clone(), flagged)
        .send(&i)
        .await;
    assert!(!sent.expect("send"), "no readOnly function yet");
    assert!(heard.quiet().await, "a gated project sent");

    declare(&s, json!({ "route": true, "readOnly": true })).await;
    let projects = read_only_projects(&s.db).await.expect("read the gate");
    assert_eq!(projects.get(&s.project_id), Some(&s.org_id));
    // The flag off for its org: still nothing, whatever the build declares.
    let unflagged = PgNotifyInvalidator::new(s.db.clone(), serving(&[]));
    assert!(!unflagged.send(&i).await.expect("send"), "flag off");
    assert!(heard.quiet().await, "an org with the flag off sent");
    // A new process reads the gate on its first send.
    let invalidator = PgNotifyInvalidator::new(s.db.clone(), flagged);
    assert!(invalidator.send(&i).await.expect("send"));
    assert_eq!(heard.next().await, Signal::Invalidation(i));

    let other = invalidation(Uuid::new_v4(), Scope::Project);
    assert!(!invalidator.send(&other).await.expect("send"));
    assert!(heard.quiet().await, "another project sent");
}

/// The staging migration task the worker fleet runs tells every process the
/// project's data shape changed (rule 11), once it has applied.
#[tokio::test]
async fn a_staging_migration_announces_its_project() {
    use agentic_core::delegation::TaskOutcome;
    use oxy_custom_apps::staging_build::StagingBuild;
    use oxy_server::custom_apps_environments_door::custom_apps_nonproduction::staging_task::{
        StagingMigrationTask, StagingStore,
    };

    // `Schema::All`: the executor's outcome is filed on the task queue.
    let db = crate::common::test_db_with(crate::common::Schema::All).await;
    let mut heard = Heard::start().await;
    let project = Uuid::new_v4();
    let build = StagingBuild {
        app_id: Uuid::new_v4(),
        app_slug: "probe",
        workspace_id: project,
        org_id: Uuid::new_v4(),
        build_pk: Uuid::new_v4(),
    };
    // An org with no OLTP staging branch applies nothing and still succeeds.
    let task = StagingMigrationTask::new(StagingStore::OltpBranch, &build, &[]);
    let outcome = crate::staging_migration_tasks::run_one(
        &db,
        "staging-migration-announces",
        task.spec().expect("encode"),
    )
    .await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(
        heard.next().await,
        Signal::Invalidation(Invalidation::project_wide(project, "migration"))
    );
}

/// What a migration or a pointer move sends through a [`Publisher`]'s
/// invalidator, recorded.
#[derive(Default)]
struct Sent(Mutex<Vec<Invalidation>>);

#[async_trait]
impl RelationInvalidator for Sent {
    async fn invalidate(&self, invalidation: Invalidation) {
        self.0.lock().unwrap().push(invalidation);
    }
}

/// A promoting publish moves production's pointer, and announces it to the
/// project once the move has committed.
#[tokio::test]
async fn a_promoting_publish_announces_its_project() {
    use crate::custom_app_functions_fixture::{BUILD_ID, FunctionSpec, bundle, seeded_tenant};
    use oxy_server::custom_apps_publish_door::custom_apps_publish::{
        OrgRef, PublishInput, publish,
    };

    let t = seeded_tenant().await;
    let workspace = crate::common::demo_workspace_id();
    let sent = Arc::new(Sent::default());
    let mut publisher = crate::publisher();
    publisher.relation_invalidator = sent.clone();
    let functions = [FunctionSpec {
        name: "probe",
        manifest: json!({ "route": true, "readOnly": true }),
        js: "export default async () => Response.json({});",
    }];
    publish(
        &publisher,
        PublishInput {
            org_ref: Some(OrgRef::Id(t.org_id)),
            app_slug: "fn-announce".to_string(),
            project_id: workspace,
            branch: None,
            build_id: BUILD_ID.to_string(),
            name: None,
            promote: true,
            tarball: bundle("fn-announce", &functions),
            manifest: None,
            source_repo: None,
            commit_sha: None,
            published_by: Some(t.guest_id),
            published_by_email: Some(oxy_authn::user::LOCAL_GUEST_EMAIL.to_string()),
            publisher: Some(oxy_access::Caller::without_credential(
                t.guest_id,
                oxy_authn::user::LOCAL_GUEST_EMAIL,
            )),
            machine_app_id: None,
            published_via: None,
            semantic_revision_id: None,
            confirm_schedule_removals: Vec::new(),
            sdk_version: None,
        },
    )
    .await
    .expect("the bundle publishes and promotes");
    let sent = sent.0.lock().unwrap();
    assert!(
        sent.contains(&Invalidation::project_wide(workspace, "promote")),
        "{sent:?}"
    );
}

/// An invalidation past the payload limit arrives, as its whole project.
#[tokio::test]
async fn an_oversized_invalidation_arrives_as_its_project() {
    let db = test_db().await;
    let mut heard = Heard::start().await;
    let project = Uuid::new_v4();
    let many = (0..500)
        .map(|n| {
            RelationKey::new(
                Plane::Oltp,
                "production",
                Some("app"),
                Some(&format!("table_{n}")),
            )
        })
        .collect();
    notify(&db, &invalidation(project, Scope::Relations(many)))
        .await
        .expect("a payload under Postgres's limit");
    let Signal::Invalidation(i) = heard.next().await else {
        panic!("an invalidation");
    };
    assert_eq!((i.project_id, i.scope), (project, Scope::Project));
}

/// A dropped connection detaches every listener, which attaches again; this
/// process's link moves its epoch, and an open stream says `reset`.
#[tokio::test]
async fn a_dropped_listener_attaches_again_and_streams_say_reset() {
    let db = test_db().await;
    install_process_listener();
    let link = listener::attached(WITHIN).await.expect("attached");
    let epoch = link.borrow().epoch;
    let target = Target {
        app_id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        environment: "production".into(),
        key: [1; 32],
    };
    let mut events = FnEvents::open(target, link, false, CancellationToken::new());
    assert_eq!(events.next().await, Some(Out::Open));
    let mut heard = Heard::start().await;

    assert!(
        drop_listeners(&db).await >= 2,
        "both listeners were dropped"
    );
    assert_eq!(heard.next().await, Signal::Detached);
    assert_eq!(heard.next().await, Signal::Attached);
    let reset = timeout(WITHIN, events.next()).await.expect("in time");
    assert_eq!(reset, Some(Out::Reset));
    let now = listener::link();
    assert!(now.attached && now.epoch > epoch, "{now:?}");
}

/// One SSE event.
#[derive(Debug)]
struct Sse {
    event: String,
    data: Value,
}

/// An `__oxy/fn-events` stream, read as it arrives.
struct Stream {
    body: BodyDataStream,
    buffer: String,
}

async fn open_stream(uri: &str) -> Stream {
    let router: Router = Router::new()
        .route(
            "/customer-apps/{*path}",
            any(custom_apps_serve::serve_dispatch),
        )
        .with_state(crate::serve_state());
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let response = router.oneshot(request).await.expect("oneshot");
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers();
    assert_eq!(headers["content-type"], "text/event-stream");
    assert_eq!(headers["cache-control"], "no-store");
    assert!(
        headers.get("content-encoding").is_none(),
        "a compressed stream"
    );
    Stream {
        body: response.into_body().into_data_stream(),
        buffer: String::new(),
    }
}

impl Stream {
    /// The next event; keep-alive comments are skipped.
    async fn next(&mut self) -> Sse {
        timeout(WITHIN, self.read())
            .await
            .expect("an event in time")
    }

    async fn read(&mut self) -> Sse {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let field = |name: &str| {
                    block
                        .lines()
                        .find_map(|line| line.strip_prefix(name))
                        .map(|value| value.trim_start().to_string())
                };
                if let (Some(event), Some(data)) = (field("event:"), field("data:")) {
                    let data = serde_json::from_str(&data).expect("JSON data");
                    return Sse { event, data };
                }
                continue;
            }
            let chunk = self.body.next().await.expect("open").expect("a chunk");
            self.buffer.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
}

/// The stream opens, then tells this app its own tags for its project's
/// invalidations, `all` for a whole project, and nothing of another's.
#[tokio::test]
async fn the_stream_tells_an_app_its_own_tags() {
    let s = seeded().await;
    serve_read_plane(&s.db, s.org_id).await;
    install_process_listener();
    let mut stream = open_stream(&format!("{}/__oxy/fn-events", base())).await;
    let open = stream.next().await;
    assert_eq!((open.event.as_str(), open.data), ("open", json!({})));

    let elsewhere = invalidation(Uuid::new_v4(), Scope::Relations(vec![orders()]));
    notify(&s.db, &elsewhere).await.expect("notify");
    let here = invalidation(s.project_id, Scope::Relations(vec![orders()]));
    notify(&s.db, &here).await.expect("notify");
    let event = stream.next().await;
    let key = tag_key(&oxy_platform::secrets::get_encryption_key(), s.org_id);
    let tag = dep_tag(&key, s.app_id, "production", &orders());
    assert_eq!(event.event, "invalidate");
    assert_eq!(event.data, json!({ "tags": [tag], "all": false }));

    notify(&s.db, &invalidation(s.project_id, Scope::Project))
        .await
        .expect("notify");
    let event = stream.next().await;
    assert_eq!(event.data, json!({ "tags": [], "all": true }));
}

/// While the app's org has `fn_read_plane` off (this process's flag cache,
/// never loaded, serves the registry default), the path is the unknown
/// reserved name it was before the read plane: `404`, never a stream.
#[tokio::test]
async fn the_stream_is_not_found_while_the_orgs_flag_is_off() {
    let _s = seeded().await;
    let router: Router = Router::new()
        .route(
            "/customer-apps/{*path}",
            any(custom_apps_serve::serve_dispatch),
        )
        .with_state(crate::serve_state());
    let uri = format!("{}/__oxy/fn-events", base());
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let response = router.oneshot(request).await.expect("oneshot");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// The stream is behind the app's own gate: a visitor who cannot open the
/// bundle cannot hold it.
#[tokio::test]
async fn the_stream_is_behind_the_apps_own_gate() {
    let _s = seeded().await;
    install_process_listener();
    let refused = get(&format!("/customer-apps/acme/{APP_SLUG}/__oxy/fn-events")).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
}

/// A lake whose every range changed `tables`.
struct Lake {
    newest: i64,
    tables: Vec<(String, String)>,
}

impl Lake {
    fn new(newest: i64, tables: &[(&str, &str)]) -> Arc<Self> {
        Arc::new(Self {
            newest,
            tables: tables
                .iter()
                .map(|(s, t)| (s.to_string(), t.to_string()))
                .collect(),
        })
    }
}

fn not_asked<T>() -> Result<T, ReadError> {
    Err(ReadError::Failed("the sweep never asks this".into()))
}

#[async_trait]
impl TableReader for Lake {
    async fn snapshots(&self, _: Uuid) -> Result<SnapshotRange, ReadError> {
        Ok(SnapshotRange {
            oldest: 1,
            newest: self.newest,
        })
    }
    async fn snapshot_at(&self, _: Uuid, _: DateTime<Utc>) -> Result<Option<i64>, ReadError> {
        Ok(Some(2))
    }
    async fn table_id(&self, _: Uuid, _: &str, _: &str) -> Result<Option<i64>, ReadError> {
        not_asked()
    }
    async fn columns(&self, _: Uuid, _: &str, _: &str) -> Result<Option<Columns>, ReadError> {
        not_asked()
    }
    async fn changed_snapshots(
        &self,
        _: Uuid,
        _: &str,
        _: &str,
        _: i64,
        _: i64,
    ) -> Result<Vec<i64>, ReadError> {
        not_asked()
    }
    async fn changes_at(&self, _: Uuid, _: &str, _: &str, _: i64) -> Result<Changed, ReadError> {
        not_asked()
    }
    async fn change_page(
        &self,
        _: Uuid,
        _: &str,
        _: &str,
        _: i64,
        _: usize,
        _: usize,
    ) -> Result<ChangePage, ReadError> {
        // bca: suppress(nargs) -- the TableReader trait fixes this signature
        not_asked()
    }
    async fn changed_tables(
        &self,
        _: Uuid,
        _: i64,
        _: i64,
    ) -> Result<Vec<(String, String)>, ReadError> {
        Ok(self.tables.clone())
    }
}

/// What the sweep sent, and what it remembers between passes.
#[derive(Default)]
struct Recorded {
    sent: Mutex<Vec<Invalidation>>,
    announced: lake_sweep::Announced,
}

impl Recorded {
    /// One sweep into this record, with `flags`: how many invalidations it
    /// sent.
    async fn sweep(&self, db: &DatabaseConnection, flags: &dyn FeatureFlags) -> usize {
        lake_sweep::sweep_once(db, flags, self, &self.announced, reader::reader())
            .await
            .expect("sweep")
    }

    fn take(&self) -> Vec<Invalidation> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }
}

#[async_trait]
impl RelationInvalidator for Recorded {
    async fn invalidate(&self, i: Invalidation) {
        self.sent.lock().unwrap().push(i);
    }
}

/// Only a project with a `reactive` function in an org with `fn_read_plane`
/// on is swept; a range announces the app tables it changed and never the
/// usage drain's or the event log's, and a range in which only those changed
/// announces nothing.
#[tokio::test]
async fn the_lake_sweep_announces_only_the_apps_tables() {
    let s = seeded().await;
    let flagged = serving(&[s.org_id]);
    reader::install_reader(Lake::new(
        5,
        &[
            ("main", "oxy_custom_app_usage"),
            ("oxy_event_log", "events"),
            ("Sales", "Orders"),
        ],
    ));
    let recorded = Recorded::default();
    assert_eq!(
        recorded.sweep(&s.db, flagged).await,
        0,
        "no project has a reactive function yet"
    );

    declare(
        &s,
        json!({ "route": true, "readOnly": true, "reactive": {} }),
    )
    .await;
    let unflagged = serving(&[]);
    let none = lake_sweep::reactive_projects(&s.db, unflagged)
        .await
        .expect("read");
    assert!(none.is_empty(), "an org with the flag off is never read");
    assert_eq!(recorded.sweep(&s.db, unflagged).await, 0);
    let projects = lake_sweep::reactive_projects(&s.db, flagged)
        .await
        .expect("read");
    assert_eq!(projects, vec![s.project_id]);
    assert_eq!(recorded.sweep(&s.db, flagged).await, 1);
    let sent = recorded.take();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (sent[0].project_id, sent[0].source.as_str()),
        (s.project_id, lake_sweep::SOURCE)
    );
    let sales = RelationKey::new(Plane::Lake, "lake", Some("sales"), Some("orders"));
    assert_eq!(
        sent[0].scope,
        Scope::Lake {
            since: 2,
            newest: 5,
            changed: Some(vec![sales]),
        }
    );

    reader::install_reader(Lake::new(
        7,
        &[
            ("main", "oxy_custom_app_usage"),
            ("oxy_event_log", "events"),
        ],
    ));
    assert_eq!(
        recorded.sweep(&s.db, flagged).await,
        0,
        "only the platform's tables changed"
    );
    assert!(recorded.take().is_empty());
}
