//! The app resolution cache's fan-out across servers, on the test's own
//! database: a drop `NOTIFY`d once reaches every listener once, on the
//! connection the read plane already uses, and a mutation's
//! `cache::invalidate_*` call reaches every server through the queue and the
//! sender without any server announcing what it only heard.
//!
//! A server is a listener here: `listener::spawn` runs one with a sink of the
//! test's own, as another replica would. Waits are on a signal arriving, never
//! on a duration.

use std::sync::Arc;
use std::time::Duration;

use oxy_airconductor::router::TlsVerification;
use oxy_custom_apps::cache::{cached_org, invalidate_app_resolution_cache_for_org, set_cached_org};
use oxy_custom_apps::cache_broadcast::{self, CacheDrop};
use oxy_custom_apps::planes::app_cache_notify;
use oxy_custom_apps::planes::read_plane_notify::notify;
use oxy_platform::db::{SslMode, listener_factory_from_env, listener_ssl_mode_from_env};
use oxy_server::custom_apps_serve_door::serve::fn_events::listener::{self, Signal};
use oxy_shared::read_plane::{INVALIDATION_VERSION, Invalidation, Scope};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::common::test_db;

/// Long enough for anything that is coming.
const WITHIN: Duration = Duration::from_secs(10);

fn verification() -> TlsVerification {
    match listener_ssl_mode_from_env().expect("the pool's ssl mode") {
        SslMode::Require => TlsVerification::RequireNoVerify,
        SslMode::VerifyFull => TlsVerification::VerifyFull,
    }
}

/// One more server's listener, and what it signals. With `apply`, each drop it
/// hears is applied to this process's cache first, as `process_sink` does.
struct Server {
    rx: mpsc::UnboundedReceiver<Signal>,
    shutdown: CancellationToken,
}

impl Server {
    async fn start(apply: bool) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();
        listener::spawn(
            listener_factory_from_env().expect("the listener's connection factory"),
            verification(),
            shutdown.clone(),
            Arc::new(move |signal| {
                if let (true, Signal::AppCache(drop)) = (apply, &signal) {
                    cache_broadcast::apply(drop);
                }
                let _ = tx.send(signal);
            }),
        );
        let mut server = Self { rx, shutdown };
        assert_eq!(server.next().await, Signal::Attached);
        server
    }

    async fn next(&mut self) -> Signal {
        timeout(WITHIN, self.rx.recv())
            .await
            .expect("a signal in time")
            .expect("the listener is running")
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

fn cache_org(slug: &str) -> Uuid {
    let now = chrono::Utc::now().fixed_offset();
    let org = entity::organizations::Model {
        id: Uuid::new_v4(),
        name: slug.into(),
        slug: slug.into(),
        logo: None,
        logo_content_type: None,
        created_at: now,
        updated_at: now,
    };
    let id = org.id;
    set_cached_org(org);
    id
}

/// Two servers each hear one drop once, in the form it was sent, and a read
/// plane notification on the same connection still arrives as itself.
#[tokio::test]
async fn one_drop_reaches_every_server_once_beside_the_read_plane() {
    let db = test_db().await;
    let (mut a, mut b) = (Server::start(false).await, Server::start(false).await);
    let drop = CacheDrop::AppSlug {
        org: format!("acme-{}", Uuid::new_v4()),
        app: "sales".into(),
    };
    app_cache_notify::send(&db, &drop).await.expect("send");
    let read_plane = Invalidation {
        v: INVALIDATION_VERSION,
        project_id: Uuid::new_v4(),
        source: "function".into(),
        scope: Scope::Project,
    };
    notify(&db, &read_plane).await.expect("read plane notify");
    for server in [&mut a, &mut b] {
        assert_eq!(server.next().await, Signal::AppCache(drop.clone()));
        assert_eq!(
            server.next().await,
            Signal::Invalidation(read_plane.clone())
        );
    }
    send_garbage(&db).await;
    for server in [&mut a, &mut b] {
        assert_eq!(
            server.next().await,
            Signal::AppCache(CacheDrop::All),
            "an unreadable payload drops everything"
        );
    }
}

/// A payload nobody can read, on the app cache channel.
async fn send_garbage(db: &sea_orm::DatabaseConnection) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_notify($1, $2)",
        [cache_broadcast::NOTIFY_CHANNEL.into(), "not json".into()],
    ))
    .await
    .expect("send garbage");
}

/// A mutation here: the entry is gone here at once, both servers hear exactly
/// the drop it made, and neither's applying it announces anything back. The
/// second drop is sent after the first has been heard and applied, so an echo
/// of the first, queued while it was applied, would arrive before it.
#[tokio::test]
async fn a_mutation_reaches_every_server_and_nothing_echoes() {
    let db = test_db().await;
    let rx = cache_broadcast::install().expect("the first install in this process");
    app_cache_notify::spawn(db, CancellationToken::new(), rx);
    let (mut a, mut b) = (Server::start(true).await, Server::start(true).await);

    let (first, second) = (
        format!("acme-{}", Uuid::new_v4()),
        format!("globex-{}", Uuid::new_v4()),
    );
    let first_id = cache_org(&first);
    invalidate_app_resolution_cache_for_org(&first);
    assert!(cached_org(first_id).is_none(), "dropped here at once");
    for server in [&mut a, &mut b] {
        assert_eq!(
            server.next().await,
            Signal::AppCache(CacheDrop::Org(first.clone()))
        );
    }

    invalidate_app_resolution_cache_for_org(&second);
    for server in [&mut a, &mut b] {
        assert_eq!(
            server.next().await,
            Signal::AppCache(CacheDrop::Org(second.clone())),
            "a heard drop was announced again"
        );
    }
}
