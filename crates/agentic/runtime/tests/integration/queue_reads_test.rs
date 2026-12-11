//! The transport's queue reads (`agentic_runtime::queue_reads`, AC1f-5) answer
//! what the orchestrator's crud answers for the same rows.
//!
//! Those reads are plain SQL outside `orchestrator/`, so they stay in this
//! crate when the orchestrator lifts. The crud they replaced at the transport's
//! call sites is the oracle: each test seeds rows through the crud, reads them
//! both ways, and compares.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(queue_reads_test)'

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_runtime::crud;
use agentic_runtime::queue_reads::{self, ChildOutcomeStatus};
use oxy_airconductor::crud as queue_crud;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

use crate::queue_support::test_db;

fn spec() -> TaskSpec {
    TaskSpec::Agent {
        agent_id: "test-agent".into(),
        question: "q".into(),
        extra: None,
    }
}

/// A root run in `workspace` and its queue row, left `queued`.
async fn queued_root(db: &DatabaseConnection, workspace: Uuid) -> String {
    let id = format!("qr-{}", Uuid::new_v4());
    crud::insert_run(db, &id, "q", None, "analytics", None, workspace)
        .await
        .expect("insert run");
    queue_crud::enqueue_task(db, &id, &id, None, &spec(), None, TaskScope::Global)
        .await
        .expect("enqueue");
    id
}

/// A run row for `id`: an outcome's child and parent are both runs.
async fn run_row(db: &DatabaseConnection, id: &str) {
    crud::insert_run(db, id, "q", None, "analytics", None, Uuid::nil())
        .await
        .expect("insert run");
}

/// Sets the row's queue columns the way the worker, the reaper and the
/// dead-letter path leave them.
async fn set_state(db: &DatabaseConnection, task_id: &str, sql_set: &str) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!("UPDATE agentic_task_queue SET {sql_set} WHERE task_id = $1"),
        [task_id.into()],
    ))
    .await
    .expect("update queue row");
}

#[tokio::test(flavor = "multi_thread")]
async fn outcome_statuses_match_the_crud_outcomes() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let parent = format!("qr-parent-{}", Uuid::new_v4());
    let other = format!("qr-parent-{}", Uuid::new_v4());
    let empty = format!("qr-parent-{}", Uuid::new_v4());
    for id in [&parent, &other, &empty] {
        run_row(&db, id).await;
    }
    for (i, status) in ["done", "failed", "cancelled"].iter().enumerate() {
        let child = format!("{parent}-c{i}");
        run_row(&db, &child).await;
        queue_crud::insert_task_outcome(&db, &child, &parent, status, Some("a"))
            .await
            .expect("outcome");
    }
    let other_child = format!("{other}-c0");
    run_row(&db, &other_child).await;
    queue_crud::insert_task_outcome(&db, &other_child, &other, "done", None)
        .await
        .expect("outcome");

    for pid in [&parent, &other, &empty] {
        let mut oracle: Vec<ChildOutcomeStatus> = queue_crud::get_outcomes_for_parent(&db, pid)
            .await
            .expect("crud outcomes")
            .into_iter()
            .map(|m| ChildOutcomeStatus {
                child_id: m.child_id,
                status: m.status,
            })
            .collect();
        let mut got = queue_reads::outcome_statuses_for_parent(&db, pid)
            .await
            .expect("queue_reads outcomes");
        oracle.sort_by(|a, b| a.child_id.cmp(&b.child_id));
        got.sort_by(|a, b| a.child_id.cmp(&b.child_id));
        assert_eq!(got, oracle, "outcomes under {pid}");
    }
    assert_eq!(
        queue_reads::outcome_statuses_for_parent(&db, &parent)
            .await
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_status_matches_the_crud_queue_entry() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let workspace = Uuid::new_v4();
    let mut ids = Vec::new();
    for set in [
        None,
        Some("queue_status = 'claimed', worker_id = 'w-1'"),
        Some("queue_status = 'completed'"),
        Some("queue_status = 'failed'"),
        Some("queue_status = 'cancelled'"),
        Some("queue_status = 'dead'"),
    ] {
        let id = queued_root(&db, workspace).await;
        if let Some(set) = set {
            set_state(&db, &id, set).await;
        }
        ids.push(id);
    }
    ids.push(format!("qr-missing-{}", Uuid::new_v4()));

    for id in &ids {
        let oracle = queue_crud::get_queue_entry(&db, id)
            .await
            .expect("crud entry")
            .map(|m| m.queue_status);
        let got = queue_reads::queue_status(&db, id)
            .await
            .expect("queue_reads status");
        assert_eq!(got, oracle, "queue status of {id}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_stats_match_the_crud_queue_entries() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let workspace = Uuid::new_v4();
    let stale = "queue_status = 'claimed', worker_id = 'w-stale', \
                 visibility_timeout_secs = 60, last_heartbeat = now() - interval '1 hour'";
    let fresh = "queue_status = 'claimed', worker_id = 'w-fresh', \
                 visibility_timeout_secs = 600, last_heartbeat = now()";
    let mut ids = Vec::new();
    for set in [
        None,
        Some(fresh),
        Some(stale),
        Some(stale),
        Some("queue_status = 'completed'"),
        Some("queue_status = 'failed'"),
        Some("queue_status = 'cancelled'"),
        Some("queue_status = 'dead', updated_at = now() - interval '2 minutes'"),
        Some("queue_status = 'dead', updated_at = now() - interval '1 minute'"),
    ] {
        let id = queued_root(&db, workspace).await;
        if let Some(set) = set {
            set_state(&db, &id, set).await;
        }
        ids.push(id);
    }

    let mut entries = Vec::new();
    for id in &ids {
        entries.push(
            queue_crud::get_queue_entry(&db, id)
                .await
                .expect("crud entry")
                .expect("row"),
        );
    }
    let count = |s: &str| entries.iter().filter(|e| e.queue_status == s).count() as u64;
    let stats = queue_reads::get_queue_stats(&db, workspace)
        .await
        .expect("queue stats");

    assert_eq!(
        (
            stats.queued,
            stats.claimed,
            stats.completed,
            stats.failed,
            stats.cancelled,
            stats.dead
        ),
        (
            count("queued"),
            count("claimed"),
            count("completed"),
            count("failed"),
            count("cancelled"),
            count("dead")
        ),
    );

    // Each listed row carries the crud's columns for the same task.
    for row in stats.stale_tasks.iter().chain(&stats.dead_tasks) {
        let e = entries
            .iter()
            .find(|e| e.task_id == row.task_id)
            .expect("listed task was seeded");
        assert_eq!(
            (
                &row.run_id,
                &row.queue_status,
                &row.worker_id,
                row.claim_count,
                row.max_claims,
                row.last_heartbeat,
                row.created_at,
                row.updated_at,
            ),
            (
                &e.run_id,
                &e.queue_status,
                &e.worker_id,
                e.claim_count,
                e.max_claims,
                e.last_heartbeat,
                e.created_at,
                e.updated_at,
            ),
            "columns of {}",
            row.task_id
        );
    }

    // The stale list is the two expired claims; the dead list is newest first.
    let mut stale_ids: Vec<&str> = stats
        .stale_tasks
        .iter()
        .map(|r| r.task_id.as_str())
        .collect();
    stale_ids.sort();
    let mut want_stale = vec![ids[2].as_str(), ids[3].as_str()];
    want_stale.sort();
    assert_eq!(stale_ids, want_stale);
    let dead_ids: Vec<&str> = stats
        .dead_tasks
        .iter()
        .map(|r| r.task_id.as_str())
        .collect();
    assert_eq!(dead_ids, vec![ids[8].as_str(), ids[7].as_str()]);
    assert!(!stats.dead_tasks_truncated);
}
