//! Retention against a real schema: the SQL behind `oxy_compile::blob_gc`'s
//! ledger, with the bucket held in memory. Skips when `OXY_DATABASE_URL` is
//! unset, per `test_support::test_db`.
//!
//! The pass is global, so every assertion is about this test's own revisions
//! and keys: another test's old revisions may go in the same pass. And the two
//! tests here hold one advisory lock ([`passes_alone`]) for as long as they
//! run: nextest gives each a process, and a pass of one would collect the
//! revisions the other has just seeded, with its own bucket.

use std::collections::BTreeSet;
use std::sync::Mutex;

use async_trait::async_trait;
use entity::{organizations, revisions, semantic_topics, semantic_views, workspaces};
use oxy_compile::blob_gc::{BlobDeleter, Limits, PgLedger, RevisionLedger, collect};
use oxy_compile::blob_store::{BlobError, BlobKind, canonical_key};
use oxy_test_utils::db::AdvisoryLock;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseBackend, DatabaseConnection,
    EntityTrait, Statement,
};
use serde_json::json;
use uuid::Uuid;

use crate::test_support::{SKIP_MSG, test_db};

const WINDOW_DAYS: u64 = 30;

/// Advisory-lock key of the retention tests, on the shared test database.
/// `BLOBGC` in ASCII; distinct from every other caller's key.
const LOCK_KEY: i64 = 0x424C_4F42_4743;

/// Held while a test seeds, runs passes and reads back, so no other test's
/// pass runs in between.
async fn passes_alone() -> AdvisoryLock {
    let url = oxy_test_utils::db::database_url().expect("set, or test_db had skipped");
    AdvisoryLock::acquire(&url, LOCK_KEY).await
}

/// The bucket: every key a delete was asked for, or a refusal.
#[derive(Default)]
struct Bucket {
    deleted: Mutex<BTreeSet<String>>,
    refuses: bool,
}

impl Bucket {
    fn deleted(&self, key: &str) -> bool {
        self.deleted.lock().unwrap().contains(key)
    }
}

#[async_trait]
impl BlobDeleter for Bucket {
    fn configured(&self) -> bool {
        true
    }

    async fn delete(&self, keys: &[String]) -> Result<(), BlobError> {
        if self.refuses {
            return Err(BlobError::Transport("AccessDenied".into()));
        }
        self.deleted.lock().unwrap().extend(keys.iter().cloned());
        Ok(())
    }
}

async fn seed_workspace(db: &DatabaseConnection) -> Uuid {
    let org = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org),
        name: Set("Retention Org".into()),
        slug: Set(format!("ret-{}", org.simple())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let workspace = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(workspace),
        name: Set("Retention Workspace".into()),
        org_id: Set(Some(org)),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    workspace
}

/// A ready main revision that finished `days_ago`, whose view rows name
/// `views` and whose one topic row names `topic`.
async fn seed_revision(
    db: &DatabaseConnection,
    workspace: Uuid,
    days_ago: i64,
    views: &[&str],
    topic: Option<&str>,
) -> Uuid {
    let id = seed_revision_row(db, workspace, days_ago).await;
    for (n, key) in views.iter().enumerate() {
        seed_view(db, id, n, key).await;
    }
    if let Some(key) = topic {
        seed_topic(db, id, key).await;
    }
    id
}

async fn seed_revision_row(db: &DatabaseConnection, workspace: Uuid, days_ago: i64) -> Uuid {
    let finished = (chrono::Utc::now() - chrono::Duration::days(days_ago)).fixed_offset();
    let id = Uuid::new_v4();
    revisions::ActiveModel {
        revision_id: Set(id),
        workspace_id: Set(workspace),
        git_sha: Set(format!("sha-{}", id.simple())),
        branch: Set(Some("main".into())),
        schema_version: Set(oxy_compile::CURRENT_SCHEMA_VERSION),
        status: Set("ready".into()),
        kind: Set("main".into()),
        owner_user_id: Set(None),
        compiler_version: Set("test".into()),
        started_at: Set(finished),
        finished_at: Set(Some(finished)),
        file_count_seen: Set(1),
        file_count_compiled: Set(1),
        file_count_failed: Set(0),
        error_summary: Set(None),
    }
    .insert(db)
    .await
    .expect("seed revision");
    id
}

async fn seed_view(db: &DatabaseConnection, revision: Uuid, n: usize, key: &str) {
    semantic_views::ActiveModel {
        revision_id: Set(revision),
        name: Set(format!("view_{n}")),
        file_path: Set(format!("semantics/view_{n}.view.yml")),
        definition: Set(json!({ "name": format!("view_{n}") })),
        compiled_sql_blob_key: Set(Some(key.to_string())),
    }
    .insert(db)
    .await
    .expect("seed view");
}

async fn seed_topic(db: &DatabaseConnection, revision: Uuid, key: &str) {
    semantic_topics::ActiveModel {
        revision_id: Set(revision),
        name: Set("topic".into()),
        file_path: Set("semantics/topic.topic.yml".into()),
        definition: Set(json!({ "name": "topic" })),
        compiled_sql_blob_key: Set(Some(key.to_string())),
    }
    .insert(db)
    .await
    .expect("seed topic");
}

async fn promote(db: &DatabaseConnection, workspace: Uuid, revision: Uuid) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE workspaces SET current_revision_id = $2 WHERE id = $1",
        [workspace.into(), revision.into()],
    ))
    .await
    .expect("promote");
}

async fn exists(db: &DatabaseConnection, revision: Uuid) -> bool {
    revisions::Entity::find_by_id(revision)
        .one(db)
        .await
        .unwrap()
        .is_some()
}

fn view(workspace: Uuid, name: &str) -> String {
    canonical_key(workspace, BlobKind::SemanticView, name, b"body")
}

/// The revisions and keys of [`retention_deletes_a_blob_once_no_revision_that_stays_names_it`].
struct Scene {
    /// Served, and as old as the oldest: being current is what keeps it.
    current: Uuid,
    /// Inside the window: the rollback horizon.
    recent: Uuid,
    /// Old and not in use, one of them in another workspace.
    collected: [Uuid; 3],
    /// Keys only collected revisions name.
    owed: Vec<String>,
    /// Keys a revision that stays names, and keys that are not a compiled blob
    /// of the workspace whose row named them.
    kept: Vec<String>,
}

async fn seed_scene(db: &DatabaseConnection) -> Scene {
    let ws = seed_workspace(db).await;
    let other_ws = seed_workspace(db).await;
    let k = |name: &str| view(ws, name);
    let old_topic = canonical_key(ws, BlobKind::SemanticTopic, "topic", b"v1");
    let current_keys = [&*k("shared_with_current"), &*k("current")];
    let current = seed_revision(db, ws, 90, &current_keys, None).await;
    promote(db, ws, current).await;
    let oldest_keys = [
        &*k("shared_with_current"),
        &*k("shared_by_two_old"),
        &*k("shared_with_recent"),
    ];
    let oldest = seed_revision(db, ws, 90, &oldest_keys, Some(&old_topic)).await;
    let old = seed_revision(db, ws, 45, &[&k("shared_by_two_old"), &k("old")], None).await;
    let recent = seed_revision(db, ws, 5, &[&k("shared_with_recent"), &k("recent")], None).await;
    // Another workspace: its own old revision, and a row holding keys that are
    // not its compiled blobs.
    let foreign = view(ws, "foreign");
    let chart = format!("runtime/charts/{other_ws}/sales.png");
    let theirs = view(other_ws, "theirs");
    let other_old = seed_revision(db, other_ws, 60, &[&theirs, &foreign, &chart], None).await;
    Scene {
        current,
        recent,
        collected: [oldest, old, other_old],
        owed: vec![k("shared_by_two_old"), k("old"), old_topic, theirs],
        kept: vec![
            k("shared_with_current"),
            k("current"),
            k("shared_with_recent"),
            k("recent"),
            foreign,
            chart,
        ],
    }
}

/// How many view rows the revisions still have.
async fn view_rows(db: &DatabaseConnection, revisions: &[Uuid]) -> i64 {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT count(*) AS n FROM semantic_views WHERE revision_id = ANY($1)",
        [revisions.to_vec().into()],
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get::<i64>("", "n")
    .unwrap()
}

#[tokio::test]
async fn retention_deletes_a_blob_once_no_revision_that_stays_names_it() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let alone = passes_alone().await;
    let scene = seed_scene(&db).await;

    let bucket = Bucket::default();
    let ledger = PgLedger::new(&db, WINDOW_DAYS);
    collect(&ledger, &bucket, Limits::default())
        .await
        .expect("retention pass");

    for gone in scene.collected {
        assert!(!exists(&db, gone).await, "old and not in use");
    }
    assert!(exists(&db, scene.current).await, "served");
    assert!(exists(&db, scene.recent).await, "inside the window");
    for key in &scene.owed {
        assert!(
            bucket.deleted(key),
            "{key}: only collected revisions named it"
        );
    }
    for key in &scene.kept {
        assert!(!bucket.deleted(key), "{key}");
    }
    // The cascade took the rows that named the keys.
    assert_eq!(view_rows(&db, &scene.collected).await, 0);

    // Idempotent: a second pass finds nothing of this test's.
    let again = Bucket::default();
    collect(&ledger, &again, Limits::default())
        .await
        .expect("second pass");
    assert!(exists(&db, scene.current).await && exists(&db, scene.recent).await);
    for key in &scene.kept {
        assert!(!again.deleted(key), "{key}");
    }
    alone.release().await;
}

/// A bucket that refuses: a revision just past the window is held for the next
/// pass; one past the hold goes, so row retention never stops for good.
#[tokio::test]
async fn a_refusing_bucket_holds_rows_only_until_the_hold_runs_out() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let alone = passes_alone().await;
    let ws = seed_workspace(&db).await;
    let current = seed_revision(&db, ws, 1, &[], None).await;
    promote(&db, ws, current).await;
    let held = seed_revision(&db, ws, 31, &[&view(ws, "held")], None).await;
    let overdue = seed_revision(&db, ws, 400, &[&view(ws, "overdue")], None).await;

    let ledger = PgLedger::new(&db, WINDOW_DAYS);
    let mine: Vec<(Uuid, bool)> = ledger
        .collectable(1_000_000)
        .await
        .expect("collectable")
        .iter()
        .filter(|c| [held, overdue, current].contains(&c.revision_id))
        .map(|c| (c.revision_id, c.overdue))
        .collect();
    assert_eq!(mine, [(overdue, true), (held, false)], "oldest first");

    let refusing = Bucket {
        refuses: true,
        ..Bucket::default()
    };
    // Every candidate in one chunk, so a refusal cannot end the pass before
    // this test's revisions are reached.
    let one_chunk = Limits {
        chunk: 1_000_000,
        ..Limits::default()
    };
    let collected = collect(&ledger, &refusing, one_chunk)
        .await
        .expect("retention pass");

    assert!(collected.held >= 1 && collected.blobs_left_behind >= 1);
    assert!(exists(&db, held).await, "kept for the next pass");
    assert!(!exists(&db, overdue).await, "past the hold");

    let bucket = Bucket::default();
    collect(&ledger, &bucket, one_chunk).await.expect("retry");
    assert!(!exists(&db, held).await);
    assert!(bucket.deleted(&view(ws, "held")));
    assert!(exists(&db, current).await);
    alone.release().await;
}
