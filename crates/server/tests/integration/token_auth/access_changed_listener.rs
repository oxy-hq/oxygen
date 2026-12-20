//! A write to the rows access is built from reaches every replica's caches:
//! the trigger's notification, and the listener that clears on it.
//!
//! Real Postgres. The two listeners a deployment has are one here: the test
//! process is the replica that did NOT make the write (the write is plain SQL,
//! as another process's would be).
//!
//! Run with:
//! `cargo nextest run -p oxy-server --test integration -E 'test(access_changed_listener)'`

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use oxy_access::Caller;
use oxy_airconductor::router::TlsVerification;
use oxy_custom_apps::auth::{cached_app_access, user_can_access_app};
use oxy_platform::db::{SslMode, listener_factory_from_env, listener_ssl_mode_from_env};
use oxy_server::access_changed_listener::{CHANNEL, clear_access_caches, spawn};
use sea_orm::{ConnectionTrait, DatabaseConnection};
use sqlx::postgres::PgListener;
use tokio_util::sync::CancellationToken;

use super::fixture;
use super::stack::{join_org, leave_org, make_staff, published_app};
use entity::org_members::OrgRole;

const WITHIN: Duration = Duration::from_secs(10);
const WINDOW: Duration = Duration::from_millis(300);

/// Every table whose writes must signal, written out here on purpose: the
/// migration's own list is what is under test.
const SIGNALLING_TABLES: &[&str] = &[
    "app_admins",
    "app_admin_scope_orgs",
    "org_members",
    "org_teams",
    "org_team_members",
    "org_frontline_members",
    "workspace_members",
    "workspace_factory_grants",
    "app_members",
    "app_team_grants",
    "partner_orgs",
    "partner_grants",
    "partner_role_bindings",
    "partner_capabilities",
];

fn verification() -> TlsVerification {
    match listener_ssl_mode_from_env().expect("the pool's ssl mode") {
        SslMode::Require => TlsVerification::RequireNoVerify,
        SslMode::VerifyFull => TlsVerification::VerifyFull,
    }
}

async fn eventually(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + WITHIN;
    while !ready().await {
        assert!(tokio::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// This process's listener, as `background()` starts it, counting its flushes.
fn start(flushes: Arc<AtomicUsize>, real: bool) -> CancellationToken {
    let shutdown = CancellationToken::new();
    spawn(
        listener_factory_from_env().expect("the listener's connection factory"),
        verification(),
        shutdown.clone(),
        Arc::new(move || {
            flushes.fetch_add(1, Ordering::SeqCst);
            if real {
                clear_access_caches();
            }
        }),
        WINDOW,
    );
    shutdown
}

async fn exec(db: &DatabaseConnection, sql: &str) {
    db.execute_unprepared(sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// Listen on the channel as a bare connection and say what arrives for `sql`.
async fn payloads_of(db: &DatabaseConnection, statements: &[String]) -> Vec<String> {
    let url = std::env::var("OXY_DATABASE_URL").expect("the test database");
    let mut listener = PgListener::connect(&url).await.expect("connect");
    listener.listen(CHANNEL).await.expect("listen");
    for sql in statements {
        exec(db, sql).await;
    }
    let mut got = Vec::new();
    while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(700), listener.recv()).await {
        got.push(n.payload().to_string());
    }
    got
}

/// Each table signals on a statement of each kind, even one that changes no
/// row (a statement trigger fires per statement), naming itself.
#[tokio::test]
async fn every_access_table_signals_on_a_write() {
    let fx = fixture().await;
    for table in SIGNALLING_TABLES {
        let got = payloads_of(&fx.db, &[format!("DELETE FROM {table} WHERE false")]).await;
        assert_eq!(got, [table.to_string()], "DELETE on {table}");
    }
    let table = "app_members";
    let insert = format!("INSERT INTO {table} SELECT * FROM {table} WHERE false");
    assert_eq!(payloads_of(&fx.db, &[insert]).await, [table], "INSERT");
    let update = format!("UPDATE {table} SET role = role WHERE false");
    assert_eq!(payloads_of(&fx.db, &[update]).await, [table], "UPDATE");
}

/// An app signals when who can open it changes or it goes, not on the writes
/// every publish makes.
#[tokio::test]
async fn an_app_signals_on_visibility_and_delete_only() {
    let fx = fixture().await;
    let visibility = "UPDATE apps SET visibility = visibility WHERE false".to_string();
    assert_eq!(payloads_of(&fx.db, &[visibility]).await, ["apps"]);
    let delete = "DELETE FROM apps WHERE false".to_string();
    assert_eq!(payloads_of(&fx.db, &[delete]).await, ["apps"]);
    let publish =
        "UPDATE apps SET name = name, published_at = published_at WHERE false".to_string();
    assert!(payloads_of(&fx.db, &[publish]).await.is_empty());
}

/// The migration's own list is the one the test names.
#[test]
fn the_migration_signals_exactly_these_tables() {
    let mut said: Vec<&str> = migration::ACCESS_CHANGED_TABLES.to_vec();
    let mut want: Vec<&str> = SIGNALLING_TABLES.to_vec();
    said.sort_unstable();
    want.sort_unstable();
    assert_eq!(said, want);
    assert_eq!(migration::ACCESS_CHANGED_CHANNEL, CHANNEL);
}

/// Another process revokes a member's reach: this replica's cached "yes" is
/// gone as soon as the signal lands, without the cache expiring.
#[tokio::test]
async fn a_removed_member_loses_a_cached_app_verdict_here() {
    let fx = fixture().await;
    join_org(&fx.db, fx.org_id, fx.user.id, OrgRole::Member).await;
    let app = published_app(&fx.db, fx.org_id, fx.workspace_id).await;
    let caller = Caller::without_credential(fx.user.id, fx.user.email.as_deref().unwrap_or(""));
    let flushes = Arc::new(AtomicUsize::new(0));
    let shutdown = start(flushes.clone(), true);
    eventually("the listener attached", async || {
        flushes.load(Ordering::SeqCst) >= 1
    })
    .await;

    assert!(user_can_access_app(&fx.db, &caller, &app).await.unwrap());
    assert_eq!(
        cached_app_access(&caller, &app),
        Some(true),
        "it was cached"
    );

    leave_org(&fx.db, fx.org_id, fx.user.id).await;
    eventually("the cached verdict was cleared", async || {
        cached_app_access(&caller, &app).is_none()
    })
    .await;
    assert!(!user_can_access_app(&fx.db, &caller, &app).await.unwrap());
    shutdown.cancel();
}

/// A staff grant made by another process is seen here at once, not after the
/// 60 s the cached "no standing" would last.
#[tokio::test]
async fn a_new_staff_grant_clears_a_cached_no_standing_here() {
    let fx = fixture().await;
    let email = "newly-staff@example.com";
    let flushes = Arc::new(AtomicUsize::new(0));
    let shutdown = start(flushes.clone(), true);
    eventually("the listener attached", async || {
        flushes.load(Ordering::SeqCst) >= 1
    })
    .await;

    let none = oxy_access::globals::grant_of_email(&fx.db, email)
        .await
        .unwrap();
    assert!(none.is_none(), "no standing, and now cached");

    make_staff(&fx.db, email).await;
    eventually("the grant is seen", async || {
        oxy_access::globals::grant_of_email(&fx.db, email)
            .await
            .unwrap()
            .is_some()
    })
    .await;
    shutdown.cancel();
}

/// One flush when it attaches (what was sent while it was away is missed), then
/// one for a whole burst, and none when nothing is written.
#[tokio::test]
async fn a_burst_is_one_flush_and_a_connect_is_one() {
    let fx = fixture().await;
    let flushes = Arc::new(AtomicUsize::new(0));
    let shutdown = start(flushes.clone(), false);
    eventually("the attach flush", async || {
        flushes.load(Ordering::SeqCst) >= 1
    })
    .await;
    tokio::time::sleep(WINDOW * 3).await;
    assert_eq!(
        flushes.load(Ordering::SeqCst),
        1,
        "nothing written, nothing flushed"
    );

    for _ in 0..25 {
        exec(&fx.db, "DELETE FROM org_members WHERE false").await;
    }
    eventually("the burst flushed", async || {
        flushes.load(Ordering::SeqCst) >= 2
    })
    .await;
    tokio::time::sleep(WINDOW * 3).await;
    assert_eq!(flushes.load(Ordering::SeqCst), 2, "25 writes, one flush");
    shutdown.cancel();
}
