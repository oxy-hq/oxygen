//! Two orgs, one Airhouse tenant (design §5.3, target): a deployment can bind
//! workspaces of two orgs to one tenant, and two apps of one slug in them
//! have one writer, so both relays would ship one `oltp_<writer>` schema. The
//! org that reaches (tenant, writer) first claims it; the other is held
//! (`HoldKind::Tenant`), naming the tenant and the owner, and nothing of its
//! lands. Another writer in the same tenant, or the same writer in another
//! tenant, is claimed by its own org and ships.
//!
//! The test database keeps `airhouse_tenants.airhouse_tenant_id` unique, as
//! the migration declares; a deployment's table can be without that, and
//! one is, so these tests drop the constraint from their own database.

use std::future::Future;
use std::sync::Arc;

use oxy_custom_apps_data::oltp_changes::relay_vocab::schema_name;
use oxy_server::custom_apps_data_door::oltp_changes::relay::sink::install_sink;
use oxy_server::custom_apps_data_door::oltp_changes::relay::tenant_writers::claim;
use oxy_server::custom_apps_data_door::oltp_changes::resync::resync;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

use super::duck::DuckSink;
use super::{Relay, SERIAL, text};
use crate::oltp_changes_fixture::{App, LEASES_SQL, with_twin_apps};

/// Bind `workspace` to the Airhouse tenant `tenant`, which another workspace
/// may already be bound to.
async fn bind(db: &DatabaseConnection, workspace: Uuid, tenant: &str) {
    db.execute_unprepared(
        "ALTER TABLE airhouse_tenants DROP CONSTRAINT IF EXISTS \
         airhouse_tenants_airhouse_tenant_id_key",
    )
    .await
    .expect("allow a shared tenant, as a deployment's table does");
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO airhouse_tenants \
           (id, workspace_id, airhouse_tenant_id, bucket, status, created_at) \
         VALUES ($1, $2, $3, 'bucket', 'active', now())",
        [Uuid::new_v4().into(), workspace.into(), tenant.into()],
    ))
    .await
    .expect("bind the workspace to the tenant");
}

/// Two twin apps (one slug, two orgs), the first's workspace bound to
/// `first_tenant` and the second's to `second_tenant`, both promoted with
/// `leases` captured. One tenant is one Airhouse: both relay into one DuckDB.
/// Two tenants are two Airhouses: each relay has a DuckDB of its own, and a
/// test installs a relay's ([`Relay::use_own_airhouse`]) before its passes,
/// since the sink is the process's. The first relay's is installed to begin.
async fn with_twins<F, Fut>(first_tenant: &'static str, second_tenant: &'static str, body: F)
where
    F: FnOnce(Relay, Relay) -> Fut,
    Fut: Future<Output = ()>,
{
    let _serial = SERIAL.lock().await;
    let duck = Arc::new(DuckSink::new());
    install_sink(duck.clone());
    Box::pin(with_twin_apps(move |first, second| async move {
        bind(&first.t.db, first.workspace, first_tenant).await;
        bind(&second.t.db, second.workspace, second_tenant).await;
        let second_duck = if first_tenant == second_tenant {
            duck.clone()
        } else {
            Arc::new(DuckSink::new())
        };
        let a = Relay { app: first, duck };
        let b = Relay {
            app: second,
            duck: second_duck,
        };
        for r in [&a, &b] {
            r.app
                .promote("chg-1", true, &[LEASES_SQL])
                .await
                .expect("the promote installs capture on leases");
        }
        body(a, b).await;
    }))
    .await;
}

impl Relay {
    /// Make this relay's DuckDB the process's sink, its Airhouse for the
    /// passes that follow.
    fn use_own_airhouse(&self) {
        install_sink(self.duck.clone());
    }
}

/// The first org to reach the shared tenant ships; the second is held, its
/// rows left in its log and none of them in Airhouse. The owner keeps its
/// claim through a resync. Another writer of the second org in the same
/// tenant is the second org's to claim.
#[tokio::test]
async fn a_second_org_in_one_tenant_is_held_and_ships_nothing() {
    with_twins("pokehouse-test", "pokehouse-test", |a, b| async move {
        a.settle().await;
        a.app
            .write("insert into leases (id, name) values (1, 'Flat A')")
            .await;
        b.app
            .write("insert into leases (id, name) values (2, 'Flat B')")
            .await;

        let shipped = a.pass().await;
        assert_eq!(shipped.shipped, 1, "the owner ships: {shipped:?}");
        let held = b.pass().await;
        assert_eq!(held.shipped, 0, "the other org ships nothing: {held:?}");
        let reason = format!(
            "Airhouse tenant 'pokehouse-test' already receives {} from org {}; two orgs \
             cannot ship one schema into one tenant",
            schema_name(&b.writer()),
            a.app.t.org_slug
        );
        assert_eq!(
            b.holds().await,
            [(b.writer(), String::new(), reason.clone())]
        );
        assert!(b.waiting(None).await >= 1, "its rows wait in its log");
        assert_eq!(
            a.changes("leases", "id"),
            [[text("1")]],
            "only the owner's row"
        );

        // A resync of the owner, and its baseline, leave its claim.
        resync(a.db(), a.app.org(), &a.app.slug, None)
            .await
            .expect("resync the owner");
        a.settle().await;
        let held = b.pass().await;
        assert_eq!(held.shipped, 0, "{held:?}");
        assert_eq!(b.holds().await, [(b.writer(), String::new(), reason)]);
        let ids = a.changes("leases", "id");
        assert!(ids.iter().all(|row| row[0] == text("1")), "{ids:?}");

        // The same tenant, another writer: the second org's to claim.
        let other = claim(b.db(), b.app.workspace, "another_writer", b.app.org())
            .await
            .expect("claim")
            .expect("the workspace has a tenant");
        assert_eq!(
            (other.tenant_id.as_str(), other.owner),
            ("pokehouse-test", b.app.org())
        );
    })
    .await;
}

/// One writer in two tenants, so two Airhouses: each org claims its own,
/// and both ship, each into its own.
#[tokio::test]
async fn one_writer_in_two_tenants_ships_from_both_orgs() {
    with_twins("tenant-a", "tenant-b", |a, b| async move {
        for r in [&a, &b] {
            r.use_own_airhouse();
            r.settle().await;
        }
        for r in [&a, &b] {
            r.use_own_airhouse();
            r.app
                .write("insert into leases (id, name) values (7, 'Flat')")
                .await;
            let shipped = r.pass().await;
            assert_eq!(shipped.shipped, 1, "{shipped:?}");
            assert!(r.holds().await.is_empty());
            assert_eq!(r.changes("leases", "id"), [[text("7")]], "its own Airhouse");
        }
        for (r, tenant) in [(&a, "tenant-a"), (&b, "tenant-b")] {
            let owned = claim(r.db(), r.app.workspace, &r.writer(), r.app.org())
                .await
                .expect("claim")
                .expect("the workspace has a tenant");
            assert_eq!(
                (owned.tenant_id.as_str(), owned.owner),
                (tenant, r.app.org())
            );
        }
    })
    .await;
}
