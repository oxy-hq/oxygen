//! The dedupe key (gap G10): at most one live task per key, decided by the
//! database, so it holds across replicas.
//!
//! Each case enqueues the way a caller does, through the kernel port inside
//! the caller's own transaction with its run row, and uses a key of its own so
//! the shared database's other rows never meet it.
//!
//! Run:
//!   cargo nextest run -p oxy-airconductor --test integration -E 'test(dedupe_key_test)'

use std::sync::Arc;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::task_queue::{DedupeKey, Enqueued, NewTask, TaskQueue};
use agentic_runtime::crud as run_crud;
use oxy_airconductor::crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DatabaseTransaction, Statement,
    TransactionTrait,
};
use tokio::sync::Barrier;

use crate::eviction_safety_test::test_db;

const ENQUEUERS: usize = 8;

fn spec() -> TaskSpec {
    TaskSpec::Custom {
        kind: "dedupe_key_test".into(),
        payload: serde_json::Value::Null,
    }
}

/// A key no other test shares.
fn fresh_key(spec: &TaskSpec) -> DedupeKey {
    DedupeKey::for_spec(spec, &[&uuid::Uuid::new_v4().to_string()])
}

fn task<'a>(id: &'a str, spec: &'a TaskSpec) -> NewTask<'a> {
    NewTask {
        task_id: id,
        run_id: id,
        parent_task_id: None,
        spec,
        policy: None,
        scope: TaskScope::Global,
        available_at: None,
    }
}

/// Open a transaction holding a fresh run row, as a caller does before it
/// enqueues the run's root task.
async fn begin_with_run(db: &DatabaseConnection, id: &str) -> DatabaseTransaction {
    let txn = db.begin().await.unwrap();
    run_crud::insert_run(
        &txn,
        id,
        "Q",
        None,
        "dedupe_key_test",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .unwrap();
    txn
}

/// The caller's whole enqueue: run row and task together, or neither when the
/// key is held.
async fn enqueue_once(db: &DatabaseConnection, id: &str, key: &DedupeKey) -> Enqueued {
    let spec = spec();
    let txn = begin_with_run(db, id).await;
    let queued = DurableTaskQueue
        .enqueue_once(&txn, task(id, &spec), key)
        .await
        .unwrap();
    match queued {
        Enqueued::Queued => txn.commit().await.unwrap(),
        Enqueued::Joined { .. } => txn.rollback().await.unwrap(),
    }
    queued
}

/// The task ids of the live rows holding `key`.
async fn live_holders(db: &DatabaseConnection, key: &DedupeKey) -> Vec<String> {
    db.query_all_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT task_id FROM agentic_task_queue \
         WHERE dedupe_key = $1 AND queue_status IN ('queued', 'claimed')",
        [key.as_str().into()],
    ))
    .await
    .unwrap()
    .into_iter()
    .map(|r| r.try_get::<String>("", "task_id").unwrap())
    .collect()
}

async fn run_exists(db: &DatabaseConnection, id: &str) -> bool {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT 1 FROM agentic_runs WHERE id = $1",
        [id.into()],
    ))
    .await
    .unwrap()
    .is_some()
}

/// Concurrent enqueuers with one key, each in its own transaction on its own
/// connection, as replicas would be: one task is queued, and every other call
/// names it.
#[tokio::test]
async fn concurrent_enqueues_with_one_key_queue_one_task() {
    let Some(db) = test_db().await else {
        return;
    };
    let key = Arc::new(fresh_key(&spec()));
    let barrier = Arc::new(Barrier::new(ENQUEUERS));
    let mut calls = Vec::with_capacity(ENQUEUERS);
    for _ in 0..ENQUEUERS {
        let (db, key, barrier) = (db.clone(), key.clone(), barrier.clone());
        calls.push(tokio::spawn(async move {
            let id = format!("dk-{}", uuid::Uuid::new_v4());
            barrier.wait().await;
            let queued = enqueue_once(&db, &id, &key).await;
            (id, queued)
        }));
    }
    let mut results = Vec::with_capacity(ENQUEUERS);
    for call in calls {
        results.push(call.await.expect("an enqueuer panicked"));
    }

    let winners: Vec<&String> = results
        .iter()
        .filter(|(_, q)| *q == Enqueued::Queued)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(winners.len(), 1, "one task queued: {results:?}");
    let winner = winners[0].clone();
    for (id, queued) in &results {
        if *id == winner {
            continue;
        }
        assert_eq!(
            *queued,
            Enqueued::Joined {
                task_id: winner.clone(),
                run_id: winner.clone()
            },
            "{id} names the task that holds the key"
        );
        assert!(!run_exists(&db, id).await, "{id}'s run row rolled back");
    }
    assert_eq!(live_holders(&db, &key).await, [winner.clone()]);
    let row = crud::get_queue_entry(&db, &winner).await.unwrap().unwrap();
    assert_eq!(row.dedupe_key.as_deref(), Some(key.as_str()));
    assert_eq!(row.queue_status, "queued");
}

/// A second enqueue that meets the first's uncommitted row waits for it: it
/// joins the task when the first commits, and queues its own when the first
/// rolls back.
#[tokio::test]
async fn an_uncommitted_holder_decides_the_second_enqueue() {
    let Some(db) = test_db().await else {
        return;
    };
    for commit in [true, false] {
        let key = Arc::new(fresh_key(&spec()));
        let spec = spec();
        let first = format!("dk-first-{}", uuid::Uuid::new_v4());
        let txn = begin_with_run(&db, &first).await;
        let queued = DurableTaskQueue
            .enqueue_once(&txn, task(&first, &spec), &key)
            .await
            .unwrap();
        assert_eq!(queued, Enqueued::Queued);

        let second = format!("dk-second-{}", uuid::Uuid::new_v4());
        let pending = {
            let (db, key, second) = (db.clone(), key.clone(), second.clone());
            tokio::spawn(async move { enqueue_once(&db, &second, &key).await })
        };
        match commit {
            true => txn.commit().await.unwrap(),
            false => txn.rollback().await.unwrap(),
        }
        let second_result = pending.await.unwrap();

        if commit {
            assert_eq!(
                second_result,
                Enqueued::Joined {
                    task_id: first.clone(),
                    run_id: first.clone()
                }
            );
            assert_eq!(live_holders(&db, &key).await, [first]);
        } else {
            assert_eq!(second_result, Enqueued::Queued);
            assert_eq!(live_holders(&db, &key).await, [second]);
        }
    }
}

/// Every terminal status frees the key: the same key queues again. A claimed
/// task still holds it.
#[tokio::test]
async fn a_finished_task_frees_its_key_and_a_claimed_one_holds_it() {
    let Some(db) = test_db().await else {
        return;
    };
    for terminal in ["completed", "failed", "cancelled", "dead"] {
        let key = fresh_key(&spec());
        let first = format!("dk-{terminal}-{}", uuid::Uuid::new_v4());
        assert_eq!(enqueue_once(&db, &first, &key).await, Enqueued::Queued);
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue SET queue_status = 'claimed', worker_id = 'w' \
             WHERE task_id = $1",
            [first.clone().into()],
        ))
        .await
        .unwrap();
        let blocked = format!("dk-blocked-{}", uuid::Uuid::new_v4());
        assert!(
            matches!(enqueue_once(&db, &blocked, &key).await, Enqueued::Joined { task_id, .. } if task_id == first),
            "a claimed task holds its key"
        );
        crud::queue::set_queue_status_unowned(&db, &first, terminal)
            .await
            .unwrap();

        let again = format!("dk-again-{}", uuid::Uuid::new_v4());
        assert_eq!(
            enqueue_once(&db, &again, &key).await,
            Enqueued::Queued,
            "a {terminal} task frees its key"
        );
        assert_eq!(live_holders(&db, &key).await, [again]);
        let old = crud::get_queue_entry(&db, &first).await.unwrap().unwrap();
        assert_eq!(
            old.dedupe_key.as_deref(),
            Some(key.as_str()),
            "the finished row keeps the key it ran under"
        );
    }
}

/// Re-enqueueing a finished task's own id with a key revives that row, as the
/// unkeyed upsert does, and the row now holds the key.
#[tokio::test]
async fn a_keyed_reenqueue_of_a_finished_task_revives_it() {
    let Some(db) = test_db().await else {
        return;
    };
    let spec = spec();
    let id = format!("dk-revive-{}", uuid::Uuid::new_v4());
    run_crud::insert_run(
        &db,
        &id,
        "Q",
        None,
        "dedupe_key_test",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .unwrap();
    DurableTaskQueue
        .enqueue(&db, task(&id, &spec))
        .await
        .unwrap();
    crud::queue::set_queue_status_unowned(&db, &id, "completed")
        .await
        .unwrap();

    let key = fresh_key(&spec);
    let queued = DurableTaskQueue
        .enqueue_once(&db, task(&id, &spec), &key)
        .await
        .unwrap();
    assert_eq!(queued, Enqueued::Queued);
    let row = crud::get_queue_entry(&db, &id).await.unwrap().unwrap();
    assert_eq!(row.queue_status, "queued");
    assert_eq!(row.dedupe_key.as_deref(), Some(key.as_str()));
}

/// Enqueues with no key are what they were: the same logical work twice is
/// two tasks, and neither row carries a key.
#[tokio::test]
async fn unkeyed_enqueues_are_unchanged() {
    let Some(db) = test_db().await else {
        return;
    };
    let spec = spec();
    let mut ids = vec![];
    for _ in 0..2 {
        let id = format!("dk-plain-{}", uuid::Uuid::new_v4());
        let txn = begin_with_run(&db, &id).await;
        DurableTaskQueue
            .enqueue(&txn, task(&id, &spec))
            .await
            .unwrap();
        txn.commit().await.unwrap();
        ids.push(id);
    }
    for id in &ids {
        let row = crud::get_queue_entry(&db, id).await.unwrap().unwrap();
        assert_eq!(row.queue_status, "queued");
        assert_eq!(row.dedupe_key, None);
    }
}

/// A dead keyed task is not revived while a newer live task holds its key, by
/// any door into `queued`: run retry (`reset_task_to_queued`), recovery
/// (`requeue_task`), and the dead-letter console's UPDATE. Each is refused with
/// the holder named, the row stays dead, and the key keeps one live holder.
#[tokio::test]
async fn reviving_a_dead_keyed_task_while_its_key_is_held_is_refused() {
    let Some(db) = test_db().await else {
        return;
    };
    let spec = spec();
    let key = fresh_key(&spec);
    let dead = format!("dk-dead-{}", uuid::Uuid::new_v4());
    assert_eq!(enqueue_once(&db, &dead, &key).await, Enqueued::Queued);
    crud::queue::set_queue_status_unowned(&db, &dead, "dead")
        .await
        .unwrap();
    let live = format!("dk-live-{}", uuid::Uuid::new_v4());
    assert_eq!(enqueue_once(&db, &live, &key).await, Enqueued::Queued);

    let held = crud::key_held_against(&db, &dead).await.unwrap().unwrap();
    assert_eq!(held.holder_task_id, live);
    assert_eq!(held.holder_run_id, live);
    assert_eq!(held.dedupe_key, key.as_str());
    assert!(
        crud::key_held_against(&db, &live).await.unwrap().is_none(),
        "the holder is not held against itself"
    );

    let retry = crud::reset_task_to_queued(&db, &dead).await.unwrap_err();
    assert!(retry.to_string().contains(&live), "{retry}");
    let recovery = crud::requeue_task(&db, &dead, &spec).await.unwrap_err();
    assert!(recovery.to_string().contains(&live), "{recovery}");
    // The console's revive, as `reenqueue_dead` writes it.
    let console = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue SET queue_status = 'queued', claim_count = 0, \
             updated_at = now() WHERE task_id = $1 AND queue_status = 'dead'",
            [dead.clone().into()],
        ))
        .await
        .unwrap_err();
    assert!(crud::is_dedupe_key_conflict(&console), "{console}");

    let row = crud::get_queue_entry(&db, &dead).await.unwrap().unwrap();
    assert_eq!(row.queue_status, "dead", "refused, not revived");
    assert_eq!(row.dedupe_key.as_deref(), Some(key.as_str()), "key kept");
    assert_eq!(live_holders(&db, &key).await, [live.clone()]);

    // Once the holder ends, the dead task revives with its key.
    crud::queue::set_queue_status_unowned(&db, &live, "completed")
        .await
        .unwrap();
    assert_eq!(crud::reset_task_to_queued(&db, &dead).await.unwrap(), 1);
    assert_eq!(live_holders(&db, &key).await, [dead]);
}
