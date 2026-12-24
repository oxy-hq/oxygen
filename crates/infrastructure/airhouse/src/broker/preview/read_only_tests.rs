//! A staff dry run's agent steps read on a preview Reader Airhouse confirmed
//! read-only: it asks for the `read_only` claim, is refused without the echo,
//! and never shares a cache entry with the preview's plain Reader.

use uuid::Uuid;

use super::super::{AirhouseTokenBroker, BrokerError, BrokerSubject, CacheEntry};
use super::tests::{KEY, TTL, broker, cred, ns, schema};
use super::{check_request, is_preview_subject};
use crate::admin::{EphemeralCredential, UserRole};

fn read_only_subject(ws: Uuid) -> BrokerSubject {
    BrokerSubject::Preview {
        workspace_id: ws,
        preview_key: KEY.into(),
        schemas: vec![],
        read_only: true,
    }
}

fn plain_subject(ws: Uuid) -> BrokerSubject {
    BrokerSubject::Preview {
        workspace_id: ws,
        preview_key: KEY.into(),
        schemas: vec![],
        read_only: false,
    }
}

fn reader(read_only: bool) -> EphemeralCredential {
    EphemeralCredential {
        read_only,
        quack_token: None,
        ..cred("reader", None)
    }
}

/// Put `cred` where a mint for `subject` as a Reader looks first.
async fn seed(
    broker: &AirhouseTokenBroker,
    ws: Uuid,
    subject: &BrokerSubject,
    cred: EphemeralCredential,
) {
    let key = broker.cache_key(ws, subject, UserRole::Reader);
    broker.cache.write().await.insert(key, CacheEntry { cred });
}

async fn cached(broker: &AirhouseTokenBroker, ws: Uuid, subject: &BrokerSubject) -> bool {
    let key = broker.cache_key(ws, subject, UserRole::Reader);
    broker.cache.read().await.contains_key(&key)
}

/// The read-only Reader asks for the claim, is audited as the preview, and
/// has a cache entry of its own that the downgrade sweep still finds.
#[test]
fn a_read_only_preview_reader_asks_for_the_claim_under_its_own_entry() {
    let ws = Uuid::nil();
    let (ro, plain) = (read_only_subject(ws), plain_subject(ws));
    assert!(ro.read_only(), "asks for read_only");
    assert!(!plain.read_only(), "the step's Reader does not");
    assert_eq!(ro.audit_subject(), plain.audit_subject());
    assert_eq!(ro.write_schemas(UserRole::Reader), None);

    let broker = broker();
    let ro_key = broker.cache_key(ws, &ro, UserRole::Reader);
    assert_ne!(ro_key, broker.cache_key(ws, &plain, UserRole::Reader));
    assert!(is_preview_subject(&ro_key.1), "{}", ro_key.1);
}

#[tokio::test]
async fn an_echoed_read_only_preview_reader_is_handed_out() {
    let (broker, ws) = (broker(), Uuid::new_v4());
    seed(&broker, ws, &read_only_subject(ws), reader(true)).await;
    let got = broker
        .mint_read_only_for_preview(ws, &ns(), TTL)
        .await
        .expect("echoed");
    assert!(got.read_only);
}

/// An Airhouse older than #256 mints a plain Reader: it is evicted, never
/// handed out, and the next mint is refused without asking again.
#[tokio::test]
async fn a_preview_reader_without_the_echo_is_refused_and_evicted() {
    let (broker, ws) = (broker(), Uuid::new_v4());
    let subject = read_only_subject(ws);
    seed(&broker, ws, &subject, reader(false)).await;
    let err = broker
        .mint_read_only_for_preview(ws, &ns(), TTL)
        .await
        .expect_err("not echoed");
    assert!(matches!(err, BrokerError::ReadOnlyUnsupported), "{err}");
    assert!(!cached(&broker, ws, &subject).await, "evicted");

    seed(&broker, ws, &subject, reader(true)).await;
    let err = broker
        .mint_read_only_for_preview(ws, &ns(), TTL)
        .await
        .expect_err("refusal kept");
    assert!(matches!(err, BrokerError::ReadOnlyUnsupported), "{err}");
}

/// A plain preview Reader in the cache never answers a read-only mint, and a
/// read-only one never answers the step's Reader: each goes to Airhouse
/// (here, nowhere) and leaves the other's entry alone.
#[tokio::test]
async fn the_plain_and_read_only_preview_readers_never_answer_for_each_other() {
    let (broker, ws) = (broker(), Uuid::new_v4());
    // Even one that echoes read_only: it was cached under the plain key.
    seed(&broker, ws, &plain_subject(ws), reader(true)).await;
    broker
        .mint_read_only_for_preview(ws, &ns(), TTL)
        .await
        .expect_err("the plain Reader's entry answered a read-only mint");
    assert!(cached(&broker, ws, &plain_subject(ws)).await, "left alone");

    // A fresh broker (the name `broker` is the one above here).
    let (broker, ws) = (super::tests::broker(), Uuid::new_v4());
    seed(&broker, ws, &read_only_subject(ws), reader(true)).await;
    broker
        .mint_for_preview(ws, &ns(), &[], UserRole::Reader, TTL)
        .await
        .expect_err("the read-only entry answered the step's Reader");
    assert!(
        cached(&broker, ws, &read_only_subject(ws)).await,
        "left alone"
    );
}

/// The claim is a Reader's with no schemas, whatever entry point built the
/// subject: on a Writer, an Admin, or with a scope it is refused before
/// anything is minted.
#[tokio::test]
async fn a_read_only_claim_with_schemas_or_on_a_writer_is_refused() {
    let scope = vec![schema("toast_pos")];
    for (schemas, role) in [
        (scope.clone(), UserRole::Writer),
        (vec![], UserRole::Writer),
        (vec![], UserRole::Admin),
        (scope.clone(), UserRole::Reader),
    ] {
        let err = check_request(KEY, &schemas, role, true).expect_err("refused");
        assert!(matches!(err, BrokerError::PreviewScope(_)), "{err}");
    }
    check_request(KEY, &[], UserRole::Reader, true).expect("a Reader with no scope");

    let (broker, ws) = (broker(), Uuid::new_v4());
    let subject = BrokerSubject::Preview {
        workspace_id: ws,
        preview_key: KEY.into(),
        schemas: scope,
        read_only: true,
    };
    let err = broker
        .evict_and_remint(ws, subject, UserRole::Writer, TTL)
        .await
        .expect_err("a read-only Writer");
    assert!(matches!(err, BrokerError::PreviewScope(_)), "{err}");
}
