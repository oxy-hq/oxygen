//! The Postgres control plane against the engine's port contract (`oxy_airdynamic::testkit`),
//! plus what only Postgres can get wrong: the promoted revision and production build a claim
//! resolves, a definition whose stored hash drifted, and two writers racing one lease.

mod builds;
mod gate;
pub(crate) mod support;

use oxy_airdynamic::batch::KeyedEffect;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{
    Claim, ClaimOutcome, DefinitionStore, EffectSink, ModelRegistry, ModuleBuild, RunLedger,
    StampOutcome,
};
use oxy_airdynamic::ports::store::RunKind;
use oxy_airdynamic::testkit::{self, WORLD, job, run_ref};
use oxy_airdynamic_wire::world::{parse_world, schema_hash};
use oxy_api_airdynamic::{
    PostgresDefinitionStore, PostgresEffectSink, PostgresModelRegistry, PostgresRunLedger,
};
use sea_orm::DatabaseConnection;
use std::sync::Arc;
use support::{Definition, PgProbe, WORLD_YAML};
use uuid::Uuid;

/// A migrated database and a workspace serving a revision: what every ledger contract needs.
async fn ledger_world() -> (DatabaseConnection, Arc<dyn RunLedger>, PgProbe, Uuid) {
    let db = support::db().await;
    let ws = Uuid::new_v4();
    support::promoted(&db, ws).await;
    let ledger: Arc<dyn RunLedger> = Arc::new(PostgresRunLedger::new(db.clone()));
    (db.clone(), ledger, PgProbe(db), ws)
}

async fn claimed(ledger: &dyn RunLedger, ws: Uuid) -> Claim {
    match ledger.claim(&job(ws)).await.expect("claim") {
        ClaimOutcome::Claimed(c) => c,
        ClaimOutcome::Busy { retry_after_us } => panic!("busy for {retry_after_us}us"),
    }
}

#[tokio::test]
async fn stalled_run_cannot_advance() {
    let (_db, ledger, probe, ws) = ledger_world().await;
    testkit::contract_stalled_run_cannot_advance(ledger, &probe, ws).await;
}

#[tokio::test]
async fn unadvanced_stamp_raises_the_floor() {
    let (_db, ledger, probe, ws) = ledger_world().await;
    testkit::contract_unadvanced_stamp_raises_the_floor(ledger, &probe, ws).await;
}

#[tokio::test]
async fn claim_is_busy_until_the_lease_expires() {
    let (_db, ledger, probe, ws) = ledger_world().await;
    testkit::contract_claim_is_busy_until_the_lease_expires(ledger, &probe, ws).await;
}

#[tokio::test]
async fn expired_lease_cannot_advance() {
    let (_db, ledger, probe, ws) = ledger_world().await;
    testkit::contract_expired_lease_cannot_advance(ledger, &probe, ws).await;
}

#[tokio::test]
async fn advance_never_moves_backward() {
    let (_db, ledger, _probe, ws) = ledger_world().await;
    testkit::contract_advance_never_moves_backward(ledger, ws).await;
}

#[tokio::test]
async fn check_summary_is_idempotent() {
    let (_db, ledger, probe, ws) = ledger_world().await;
    testkit::contract_check_summary_is_idempotent(ledger, &probe, ws).await;
}

#[tokio::test]
async fn registry_ids_are_stable() {
    let db = support::db().await;
    let ws = Uuid::new_v4();
    support::workspace(&db, ws).await;
    let reg: Arc<dyn ModelRegistry> = Arc::new(PostgresModelRegistry::new(db.clone()));
    testkit::contract_registry_ids_are_stable(reg.clone(), ws).await;
    // Another workspace's identical identity is another model.
    let other = Uuid::new_v4();
    let ident = oxy_airdynamic::ports::control::ModelIdentity {
        world: Arc::from(WORLD),
        producer: Arc::from("a"),
        model_version: Arc::from("v1"),
        config_hash: Arc::from(""),
    };
    let mine = reg.upsert(ws, std::slice::from_ref(&ident)).await.unwrap();
    let theirs = reg.upsert(other, &[ident]).await.unwrap();
    assert_ne!(mine, theirs, "a model id is per workspace");
    assert!(reg.upsert(ws, &[]).await.unwrap().is_empty());
}

/// A `config_hash` is free text from the producer (a git SHA is 40 characters, a content hash
/// 64), so a long one registers and reads back as the same model.
#[tokio::test]
async fn a_long_config_hash_registers() {
    let db = support::db().await;
    let reg = PostgresModelRegistry::new(db);
    let ws = Uuid::new_v4();
    let long = oxy_airdynamic::ports::control::ModelIdentity {
        world: Arc::from(WORLD),
        producer: Arc::from("a"),
        model_version: Arc::from("v1"),
        config_hash: Arc::from("f".repeat(64)),
    };
    let first = reg.upsert(ws, std::slice::from_ref(&long)).await.unwrap();
    let again = reg.upsert(ws, &[long]).await.unwrap();
    assert_eq!(first, again, "the same identity is the same model");
}

/// A write the database rejects as bad data fails the same way on every retry, so it is
/// `Refused`, never the retryable `Unavailable`: a NUL byte in text is SQLSTATE 22021
/// (class 22).
#[tokio::test]
async fn a_data_exception_is_refused_not_retried() {
    let db = support::db().await;
    let reg = PostgresModelRegistry::new(db);
    let bad = oxy_airdynamic::ports::control::ModelIdentity {
        world: Arc::from(WORLD),
        producer: Arc::from("a\0b"),
        model_version: Arc::from("v1"),
        config_hash: Arc::from("c"),
    };
    match reg.upsert(Uuid::new_v4(), &[bad]).await {
        Err(PortError::Refused(m)) => assert!(m.contains("SQLSTATE 22"), "{m}"),
        other => panic!("expected Refused, got {other:?}"),
    }
}

#[tokio::test]
async fn definitions_load_by_revision_and_world() {
    let db = support::db().await;
    let ws = Uuid::new_v4();
    let rev = support::promoted(&db, ws).await;
    let hash = schema_hash(&parse_world(WORLD_YAML).unwrap());
    support::define(
        &db,
        Definition {
            ws,
            rev,
            world: WORLD,
            source: WORLD_YAML,
            schema_hash: hex::encode(hash),
        },
    )
    .await;
    let store = PostgresDefinitionStore::new(db.clone());
    let rev_s = rev.to_string();

    let loaded = store
        .load(ws, &rev_s, WORLD)
        .await
        .unwrap()
        .expect("compiled");
    assert_eq!(loaded.schema_hash, hash);
    assert_eq!(&*loaded.revision, rev_s.as_str());
    assert_eq!(loaded.def.name, WORLD);
    assert_eq!(loaded.def.revision, rev_s, "the def carries its revision");

    assert_eq!(store.load(ws, &rev_s, "other_world").await.unwrap(), None);
    let other_rev = support::revision(&db, ws).await.to_string();
    assert_eq!(store.load(ws, &other_rev, WORLD).await.unwrap(), None);
    assert_eq!(
        store.load(Uuid::new_v4(), &rev_s, WORLD).await.unwrap(),
        None,
        "another workspace never reads this one's row"
    );
    assert!(matches!(
        store.load(ws, "not-a-revision", WORLD).await,
        Err(PortError::Refused(_))
    ));
}

#[tokio::test]
async fn definition_with_drifted_hash_is_not_compiled() {
    let db = support::db().await;
    let ws = Uuid::new_v4();
    let rev = support::promoted(&db, ws).await;
    let def = |world, source, schema_hash| Definition {
        ws,
        rev,
        world,
        source,
        schema_hash,
    };
    support::define(&db, def(WORLD, WORLD_YAML, hex::encode([0u8; 16]))).await;
    support::define(&db, def("broken", "name: [", hex::encode([0u8; 16]))).await;
    let store = PostgresDefinitionStore::new(db.clone());
    let rev = rev.to_string();
    assert_eq!(
        store.load(ws, &rev, WORLD).await.unwrap(),
        None,
        "drifted hash"
    );
    assert_eq!(
        store.load(ws, &rev, "broken").await.unwrap(),
        None,
        "no parse"
    );
}

#[tokio::test]
async fn claim_with_no_production_build_returns_none_build() {
    let db = support::db().await;
    let ws = Uuid::new_v4();
    let rev = support::promoted(&db, ws).await;
    let ledger = PostgresRunLedger::new(db.clone());

    // Only a staging build: production has none.
    support::serve_build(&db, ws, WORLD, "staging", [3; 16]).await;
    let first = claimed(&ledger, ws).await;
    assert_eq!(first.build, None);
    assert_eq!(&*first.revision, rev.to_string().as_str());
    assert_eq!(first.watermark, None);
    ledger.advance(&job(ws), &first, 4).await.unwrap();

    let build = support::serve_build(&db, ws, WORLD, "production", [5; 16]).await;
    let second = claimed(&ledger, ws).await;
    assert_eq!(
        second.build,
        Some(ModuleBuild {
            id: Arc::from(build.to_string()),
            schema_hash: [5; 16],
            store_key: Some(oxy_api_airdynamic::store_key(ws, WORLD)),
        })
    );
    assert_eq!(second.watermark, Some(4));
}

/// A stored build hash that will not parse must not fail the claim: an `observe: exact` world
/// runs without a build, and the claim cannot tell the kinds apart. It claims with no build
/// (a module world then stops on `NoBuild`).
#[tokio::test]
async fn a_malformed_build_hash_claims_with_no_build() {
    let db = support::db().await;
    let ws = Uuid::new_v4();
    support::promoted(&db, ws).await;
    let ledger = PostgresRunLedger::new(db.clone());
    support::serve_build(&db, ws, WORLD, "production", [5; 16]).await;
    support::exec(
        &db,
        "UPDATE airdynamic_builds SET schema_hash = 'not-a-hash' WHERE workspace_id = $1",
        vec![ws.into()],
    )
    .await;
    assert_eq!(claimed(&ledger, ws).await.build, None);
}

/// A stored build-store key that is not a UUID keeps the build, with no key: the module runner
/// then refuses it by name (`build has no store key`), and an `observe: exact` world never asks.
#[tokio::test]
async fn a_malformed_store_key_claims_the_build_with_no_key() {
    let db = support::db().await;
    let ws = Uuid::new_v4();
    support::promoted(&db, ws).await;
    let ledger = PostgresRunLedger::new(db.clone());
    let build = support::serve_build(&db, ws, WORLD, "production", [5; 16]).await;
    support::exec(
        &db,
        "UPDATE airdynamic_builds SET store_key = 'builds/key' WHERE workspace_id = $1",
        vec![ws.into()],
    )
    .await;
    assert_eq!(
        claimed(&ledger, ws).await.build,
        Some(ModuleBuild {
            id: Arc::from(build.to_string()),
            schema_hash: [5; 16],
            store_key: None,
        })
    );
}

#[tokio::test]
async fn claim_without_a_promoted_revision_is_unavailable_and_takes_no_lease() {
    let db = support::db().await;
    let ws = Uuid::new_v4();
    support::workspace(&db, ws).await;
    let ledger = PostgresRunLedger::new(db.clone());
    match ledger.claim(&job(ws)).await {
        Err(PortError::Unavailable(m)) => assert!(m.contains("no promoted revision"), "{m}"),
        other => panic!("expected Unavailable, got {other:?}"),
    }
    let rev = support::revision(&db, ws).await;
    support::promote(&db, ws, rev).await;
    claimed(&ledger, ws).await;
}

#[tokio::test]
async fn effect_sink_refuses_any_effect() {
    let db = support::db().await;
    let sink = PostgresEffectSink::new(db);
    let run = run_ref(Uuid::new_v4(), "run-1", RunKind::Score);
    sink.execute(&run, &[]).await.expect("nothing to do");
    let effect = KeyedEffect {
        effect_key: "k".into(),
        kind: Arc::from("notify"),
        payload: "{}".into(),
    };
    assert!(matches!(
        sink.execute(&run, &[effect]).await,
        Err(PortError::Refused(_))
    ));
}

/// `n` stamps at the same clock reading, in order.
async fn stamps(ledger: PostgresRunLedger, ws: Uuid, claim: Claim, n: usize) -> Vec<StampOutcome> {
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(ledger.stamp(&job(ws), &claim, 1_000).await.unwrap());
    }
    out
}

fn stamped(outcomes: &[StampOutcome]) -> Vec<i64> {
    outcomes
        .iter()
        .map(|o| match o {
            StampOutcome::Stamped(t) => *t,
            StampOutcome::LeaseLost => panic!("the holder lost its lease"),
        })
        .collect()
}

#[tokio::test]
async fn concurrent_stamps_are_distinct() {
    let (_db, _, probe, ws) = ledger_world().await;
    let ledger = PostgresRunLedger::new(probe.0.clone());

    // Two pods race one claim: exactly one wins.
    let j = job(ws);
    let (a, b) = tokio::join!(ledger.claim(&j), ledger.claim(&j));
    let won: Vec<Claim> = [a.unwrap(), b.unwrap()]
        .into_iter()
        .filter_map(|o| match o {
            ClaimOutcome::Claimed(c) => Some(c),
            ClaimOutcome::Busy { .. } => None,
        })
        .collect();
    assert_eq!(won.len(), 1, "one claim wins the race");
    let stale = won.into_iter().next().unwrap();
    testkit::LedgerProbe::stall(&probe, ws).await;
    let holder = claimed(&ledger, ws).await;

    // The holder stamps from two tasks and the stale claim from a third, all at one reading.
    let (x, y, lost) = tokio::join!(
        stamps(ledger.clone(), ws, holder.clone(), 100),
        stamps(ledger.clone(), ws, holder.clone(), 100),
        stamps(ledger.clone(), ws, stale, 100),
    );
    assert!(lost.iter().all(|o| *o == StampOutcome::LeaseLost));
    let (x, y) = (stamped(&x), stamped(&y));
    for seq in [&x, &y] {
        assert!(seq.windows(2).all(|w| w[0] < w[1]), "strictly increasing");
    }
    let mut all: Vec<i64> = x.iter().chain(&y).copied().collect();
    all.sort_unstable();
    assert_eq!(
        all,
        (1_000..1_200).collect::<Vec<_>>(),
        "200 distinct stamps"
    );
    assert_eq!(
        testkit::LedgerProbe::last_written_at(&probe, &job(ws)).await,
        Some(1_199)
    );
}
