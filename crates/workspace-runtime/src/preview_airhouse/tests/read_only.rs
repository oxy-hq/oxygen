//! React's read-only path through the preview connector: the same verifier
//! and overlay as every batch, on a credential Airhouse confirmed read-only,
//! and a write or a transaction refused before anything is checked out.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use airhouse::UserRole;
use airhouse::preview_sql::RewriteOptions;

use super::super::{Endpoint, Mint, credential_for};
use super::fake::{FakeAirhouse, WITHHELD};
use super::{connector, opts, over, p, q, shadowing};
use agentic_connector::preview_airhouse::{Scope, Use};

const READ: &str = "SELECT * FROM toast_pos.orders";

/// React's read reaches Airhouse on `Scope::ReadOnly`, overlaid: it reads the
/// copy the run's map records, as the steps around it do.
#[tokio::test]
async fn a_read_only_query_reads_the_copy_on_the_read_only_credential() {
    let fake = Arc::new(FakeAirhouse::default());
    let conn = over(&fake, shadowing(&[("toast_pos", "orders")]), opts());
    assert!(conn.supports_read_only());
    conn.execute_query_read_only(READ, 10)
        .await
        .expect("a read");
    assert_eq!(fake.checkouts(), vec![Scope::ReadOnly]);
    assert_eq!(fake.usages(), vec![Use::Shared]);
    let sent = fake.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("#1 query "), "{sent:?}");
    assert!(
        sent[0].contains(&format!("{}.\"orders\"", q("toast_pos"))),
        "{sent:?}"
    );
}

/// Under `read_live_only` the same read goes to the live table.
#[tokio::test]
async fn a_read_only_query_reads_live_under_read_live_only() {
    let fake = Arc::new(FakeAirhouse::default());
    let live_only = RewriteOptions {
        read_live_only: true,
        ..opts()
    };
    over(&fake, shadowing(&[("toast_pos", "orders")]), live_only)
        .execute_query_read_only(READ, 10)
        .await
        .expect("a read");
    assert_eq!(fake.checkouts(), vec![Scope::ReadOnly]);
    let sent = fake.sent().pop().unwrap();
    assert!(sent.contains("toast_pos.orders"), "{sent}");
    assert!(!sent.contains("preview_"), "{sent}");
}

/// A write the run records (one a step could send) and a `BEGIN` are refused
/// on the read-only path with nothing checked out; the same write through
/// `execute_statement` is the control, so the refusal is this path's.
#[tokio::test]
async fn a_read_only_query_that_writes_or_opens_a_transaction_checks_nothing_out() {
    let own = format!("INSERT INTO {}.\"orders\" VALUES (1)", q("toast_pos"));
    for sql in [
        own.clone(),
        format!("SELECT 1; {own}"),
        "BEGIN; SELECT * FROM toast_pos.orders; COMMIT".to_string(),
        "DELETE FROM toast_pos.orders".into(),
        format!("CREATE SCHEMA {}", q("scratch")),
    ] {
        let fake = Arc::new(FakeAirhouse::default());
        let err = connector(&fake)
            .execute_query_read_only(&sql, 10)
            .await
            .expect_err(&format!("`{sql}` ran on the read-only path"))
            .to_string();
        assert!(err.contains("Nothing was sent"), "{sql}: {err}");
        assert!(fake.checkouts().is_empty(), "`{sql}` opened a connection");
        assert!(fake.sent().is_empty(), "`{sql}`: {:?}", fake.sent());
    }

    let fake = Arc::new(FakeAirhouse::default());
    connector(&fake)
        .execute_statement(&own)
        .await
        .expect("a step's recorded write");
    assert_eq!(fake.checkouts(), vec![Scope::Writer(vec![p("toast_pos")])]);
}

/// Readiness is the read-only checkout: it passes where the credential is
/// minted, and passes the refusal through where Airhouse withholds the claim,
/// where a read sends nothing either.
#[tokio::test]
async fn read_only_ready_passes_the_backends_refusal_through() {
    let fake = Arc::new(FakeAirhouse::default());
    connector(&fake)
        .read_only_ready()
        .await
        .expect("a read-only credential");
    assert_eq!(fake.checkouts(), vec![Scope::ReadOnly]);
    assert!(fake.sent().is_empty(), "the probe sends no SQL");

    let old = Arc::new(FakeAirhouse::withholding_read_only());
    let conn = connector(&old);
    let err = conn.read_only_ready().await.expect_err("withheld");
    assert!(err.to_string().contains(WITHHELD), "{err}");
    conn.execute_query_read_only(READ, 10)
        .await
        .expect_err("no read-only credential to read on");
    assert!(old.sent().is_empty(), "{:?}", old.sent());
}

/// The production backend mints the read-only Reader through
/// `mint_read_only_for_preview` (refused without the echo) on the analytics
/// endpoint, never the step's plain Reader mint.
#[test]
fn the_read_only_scope_mints_the_read_only_preview_reader() {
    assert_eq!(
        credential_for(&Scope::ReadOnly),
        (Endpoint::Analytics, Mint::ReadOnly)
    );
    assert_eq!(
        credential_for(&Scope::Reader),
        (
            Endpoint::Analytics,
            Mint::Preview {
                role: UserRole::Reader,
                schemas: &[],
            }
        )
    );
    let schemas = vec![p("toast_pos")];
    assert_eq!(
        credential_for(&Scope::Writer(schemas.clone())),
        (
            Endpoint::Primary,
            Mint::Preview {
                role: UserRole::Writer,
                schemas: &schemas,
            }
        )
    );
}
