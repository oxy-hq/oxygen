//! The collector against a ledger and a bucket held in memory: which keys go,
//! in what order, and what a refusal or a crash leaves behind.
//!
//! The ledger here states the retention rule in Rust (`Revision::collectable`);
//! the SQL that states it for Postgres is checked against a real schema in
//! `oxy-compile-runtime`'s `maintenance` tests.

use std::collections::{BTreeSet, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use sea_orm::DbErr;
use uuid::Uuid;

use super::*;
use crate::blob_store::{BlobKind, canonical_key};

const WINDOW_DAYS: u64 = 30;
const HOLD_DAYS: u64 = BLOB_FAILURE_HOLD.as_secs() / 86_400;

#[derive(Clone)]
struct Revision {
    id: Uuid,
    workspace: Uuid,
    /// Days since it finished; `None` while it is still compiling.
    finished_days_ago: Option<u64>,
    /// A workspace serves it, or a build or an environment pins it.
    in_use: bool,
    keys: Vec<String>,
}

impl Revision {
    fn collectable(&self) -> bool {
        self.finished_days_ago.is_some_and(|d| d > WINDOW_DAYS) && !self.in_use
    }

    fn overdue(&self) -> bool {
        self.finished_days_ago
            .is_some_and(|d| d > WINDOW_DAYS + HOLD_DAYS)
    }
}

/// What happened, in order: the proof that blobs go before rows.
type Events = Mutex<Vec<String>>;

#[derive(Default)]
struct World {
    revisions: Mutex<Vec<Revision>>,
    objects: Mutex<BTreeSet<String>>,
    events: Events,
    /// The bucket refuses every delete.
    store_refuses: AtomicBool,
    /// The next row delete fails, once: a pass that died between the steps.
    row_delete_fails_once: AtomicBool,
    no_bucket: bool,
}

impl World {
    /// A finished revision whose rows name `keys`, every one of them uploaded.
    fn revision(&self, workspace: Uuid, days_ago: u64, in_use: bool, keys: &[&str]) -> Uuid {
        let id = Uuid::new_v4();
        let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
        self.objects.lock().unwrap().extend(keys.iter().cloned());
        self.revisions.lock().unwrap().push(Revision {
            id,
            workspace,
            finished_days_ago: Some(days_ago),
            in_use,
            keys,
        });
        id
    }

    fn has_revision(&self, id: Uuid) -> bool {
        self.revisions.lock().unwrap().iter().any(|r| r.id == id)
    }

    fn has_object(&self, key: &str) -> bool {
        self.objects.lock().unwrap().contains(key)
    }

    fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }

    async fn pass(&self) -> Result<Collected, DbErr> {
        collect(self, self, Limits::default()).await
    }
}

#[async_trait]
impl RevisionLedger for World {
    async fn collectable(&self, limit: u64) -> Result<Vec<Candidate>, DbErr> {
        let mut due: Vec<Revision> = self
            .revisions
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.collectable())
            .cloned()
            .collect();
        due.sort_by_key(|r| (std::cmp::Reverse(r.finished_days_ago), r.id));
        Ok(due
            .iter()
            .take(limit as usize)
            .map(|r| Candidate {
                revision_id: r.id,
                overdue: r.overdue(),
            })
            .collect())
    }

    async fn keys_named_by(&self, revisions: &[Uuid]) -> Result<Vec<NamedKey>, DbErr> {
        self.events.lock().unwrap().push("read keys".into());
        Ok(self
            .revisions
            .lock()
            .unwrap()
            .iter()
            .filter(|r| revisions.contains(&r.id))
            .flat_map(|r| {
                r.keys.iter().map(|key| NamedKey {
                    workspace_id: r.workspace,
                    key: key.clone(),
                })
            })
            .collect())
    }

    async fn keys_kept(
        &self,
        revisions: &[Uuid],
        keys: &[String],
    ) -> Result<HashSet<String>, DbErr> {
        let all = self.revisions.lock().unwrap();
        let workspaces: HashSet<Uuid> = all
            .iter()
            .filter(|r| revisions.contains(&r.id))
            .map(|r| r.workspace)
            .collect();
        Ok(all
            .iter()
            .filter(|r| workspaces.contains(&r.workspace) && !r.collectable())
            .flat_map(|r| r.keys.iter())
            .filter(|k| keys.contains(k))
            .cloned()
            .collect())
    }

    async fn delete(&self, revisions: &[Uuid]) -> Result<u64, DbErr> {
        if self.row_delete_fails_once.swap(false, Ordering::SeqCst) {
            return Err(DbErr::Custom("the pass died before its row delete".into()));
        }
        let mut all = self.revisions.lock().unwrap();
        let before = all.len();
        all.retain(|r| !(revisions.contains(&r.id) && r.collectable()));
        let gone = (before - all.len()) as u64;
        if gone > 0 {
            self.events.lock().unwrap().push(format!("rows {gone}"));
        }
        Ok(gone)
    }
}

#[async_trait]
impl BlobDeleter for World {
    fn configured(&self) -> bool {
        !self.no_bucket
    }

    async fn delete(&self, keys: &[String]) -> Result<(), BlobError> {
        if self.store_refuses.load(Ordering::SeqCst) {
            return Err(BlobError::Transport("AccessDenied".into()));
        }
        let mut objects = self.objects.lock().unwrap();
        for key in keys {
            objects.remove(key);
        }
        self.events
            .lock()
            .unwrap()
            .push(format!("blobs {}", keys.len()));
        Ok(())
    }
}

fn view(workspace: Uuid, name: &str, body: &str) -> String {
    canonical_key(workspace, BlobKind::SemanticView, name, body.as_bytes())
}

fn topic(workspace: Uuid, name: &str, body: &str) -> String {
    canonical_key(workspace, BlobKind::SemanticTopic, name, body.as_bytes())
}

#[tokio::test]
async fn a_blob_goes_once_every_revision_that_names_it_is_collectable() {
    let world = World::default();
    let ws = Uuid::new_v4();
    let (orders, old_sales, new_sales, old_topic) = (
        view(ws, "orders", "v1"),
        view(ws, "sales", "v1"),
        view(ws, "sales", "v2"),
        topic(ws, "revenue", "v1"),
    );
    // `orders` never changed; `sales` did, and the topic was removed.
    let old = world.revision(ws, 45, false, &[&orders, &old_sales, &old_topic]);
    let current = world.revision(ws, 40, true, &[&orders, &new_sales]);

    let collected = world.pass().await.unwrap();

    assert_eq!(
        collected,
        Collected {
            revisions: 1,
            blobs: 2,
            ..Collected::default()
        }
    );
    assert!(!world.has_revision(old));
    assert!(world.has_revision(current), "the served revision stays");
    assert!(!world.has_object(&old_sales) && !world.has_object(&old_topic));
    assert!(
        world.has_object(&orders),
        "the served revision names it too"
    );
    assert!(world.has_object(&new_sales));
}

/// Served, pinned, inside the window, or still compiling: each keeps its rows
/// and every key it names, however old the revisions around it are.
#[tokio::test]
async fn a_revision_that_stays_keeps_its_rows_and_its_blobs() {
    let world = World::default();
    let ws = Uuid::new_v4();
    let key = |n: &str| view(ws, n, "body");
    let (pinned_key, recent_key, compiling_key, shared) = (
        key("pinned"),
        key("recent"),
        key("compiling"),
        key("shared"),
    );
    // In use and old: a workspace's current revision, a build's pin, an
    // environment's pin.
    let pinned = world.revision(ws, 400, true, &[&pinned_key, &shared]);
    // Not in use, and inside the window: the rollback horizon.
    let recent = world.revision(ws, WINDOW_DAYS, false, &[&recent_key, &shared]);
    let compiling = world.revision(ws, 0, false, &[&compiling_key]);
    world
        .revisions
        .lock()
        .unwrap()
        .last_mut()
        .unwrap()
        .finished_days_ago = None;
    let old = world.revision(ws, 90, false, &[&shared]);

    let collected = world.pass().await.unwrap();

    assert_eq!(collected.revisions, 1);
    assert_eq!(collected.blobs, 0, "every key is still named");
    assert!(!world.has_revision(old));
    for kept in [pinned, recent, compiling] {
        assert!(world.has_revision(kept));
    }
    for kept in [&pinned_key, &recent_key, &compiling_key, &shared] {
        assert!(world.has_object(kept), "{kept}");
    }
}

/// A key is content-addressed inside a workspace, so another workspace with the
/// same view is another key; and a row can only delete under its own prefix.
#[tokio::test]
async fn a_revision_never_deletes_outside_its_own_compiled_blobs() {
    let world = World::default();
    let (ws, other_ws) = (Uuid::new_v4(), Uuid::new_v4());
    let mine = view(ws, "orders", "v1");
    let theirs = view(other_ws, "orders", "v1");
    let chart = format!("runtime/charts/{ws}/sales.png");
    let result = format!("runtime/results/{ws}/abc.parquet");
    let rollup = format!("runtime/preagg/{ws}/orders__deadbeef.parquet");
    let mirror = format!("workspaces/{ws}/duckdb/local/0123456789abcdef-orders.parquet");
    world.revision(other_ws, 5, true, &[&theirs]);
    // A row holding keys the compiler never writes there: the objects exist,
    // and nothing else names them.
    world.revision(
        ws,
        90,
        false,
        &[&mine, &theirs, &chart, &result, &rollup, &mirror],
    );

    let collected = world.pass().await.unwrap();

    assert_eq!((collected.revisions, collected.blobs), (1, 1));
    assert!(!world.has_object(&mine));
    for kept in [&theirs, &chart, &result, &rollup, &mirror] {
        assert!(world.has_object(kept), "{kept}");
    }
}

#[tokio::test]
async fn blobs_go_before_the_rows_that_name_them() {
    let world = World::default();
    let ws = Uuid::new_v4();
    world.revision(ws, 90, false, &[&view(ws, "a", "1"), &topic(ws, "b", "1")]);

    world.pass().await.unwrap();

    assert_eq!(world.events(), ["read keys", "blobs 2", "rows 1"]);
}

/// The pass dies after the objects are deleted and before the rows are. The
/// rows still name the revision's keys, so the next pass finishes the work.
#[tokio::test]
async fn a_pass_that_dies_between_the_two_steps_is_finished_by_the_next() {
    let world = World::default();
    let ws = Uuid::new_v4();
    let key = view(ws, "orders", "v1");
    let old = world.revision(ws, 90, false, &[&key]);
    world.row_delete_fails_once.store(true, Ordering::SeqCst);

    assert!(world.pass().await.is_err());
    assert!(!world.has_object(&key), "the object went first");
    assert!(world.has_revision(old), "and the row still names it");

    let collected = world.pass().await.unwrap();

    // The second delete of the key is a no-op the store answers as done.
    assert_eq!((collected.revisions, collected.blobs), (1, 1));
    assert!(!world.has_revision(old));
    assert_eq!(world.pass().await.unwrap(), Collected::default());
}

/// A store that refuses keeps the rows for the next pass, except those past
/// the hold, which go so that row retention is never stopped for good.
#[tokio::test]
async fn a_refused_delete_holds_the_rows_until_the_hold_runs_out() {
    let world = World::default();
    let ws = Uuid::new_v4();
    let (held_key, overdue_key) = (view(ws, "held", "1"), view(ws, "overdue", "1"));
    let held = world.revision(ws, WINDOW_DAYS + 1, false, &[&held_key]);
    let overdue = world.revision(ws, WINDOW_DAYS + HOLD_DAYS + 1, false, &[&overdue_key]);
    world.store_refuses.store(true, Ordering::SeqCst);

    let collected = world.pass().await.unwrap();

    assert_eq!(
        collected,
        Collected {
            revisions: 1,
            blobs: 0,
            held: 1,
            blobs_left_behind: 1,
            more: false,
        }
    );
    assert!(world.has_revision(held), "kept so its keys can be retried");
    assert!(!world.has_revision(overdue));
    assert!(world.has_object(&held_key) && world.has_object(&overdue_key));

    // The store recovers: the held revision's blob and rows go. The overdue
    // one's object has no row left to name it and stays.
    world.store_refuses.store(false, Ordering::SeqCst);
    let collected = world.pass().await.unwrap();

    assert_eq!((collected.revisions, collected.blobs), (1, 1));
    assert!(!world.has_revision(held) && !world.has_object(&held_key));
    assert!(world.has_object(&overdue_key));
}

/// A refusal ends the pass: the next chunk would meet the same store, and the
/// held revisions would be picked again.
#[tokio::test]
async fn a_refusal_ends_the_pass() {
    let world = World::default();
    let ws = Uuid::new_v4();
    for n in 0..5 {
        let key = view(ws, &format!("v{n}"), "1");
        world.revision(ws, WINDOW_DAYS + 1, false, &[&key]);
    }
    world.store_refuses.store(true, Ordering::SeqCst);
    let limits = Limits {
        chunk: 2,
        chunks: 10,
        budget: Duration::from_secs(3600),
    };

    let collected = collect(&world, &world, limits).await.unwrap();

    assert_eq!((collected.held, collected.revisions), (2, 0));
    assert_eq!(world.events(), ["read keys"], "one chunk was tried");
}

#[tokio::test]
async fn a_pass_stops_on_its_chunk_count_and_on_its_time_budget() {
    let world = World::default();
    let ws = Uuid::new_v4();
    for n in 0..7 {
        world.revision(ws, 60 + n, false, &[&view(ws, &format!("v{n}"), "1")]);
    }
    let by_count = Limits {
        chunk: 2,
        chunks: 2,
        budget: Duration::from_secs(3600),
    };
    let collected = collect(&world, &world, by_count).await.unwrap();
    assert_eq!((collected.revisions, collected.more), (4, true));

    // No time left: one chunk, and the rest is the next pass's.
    let by_time = Limits {
        chunk: 2,
        chunks: 10,
        budget: Duration::ZERO,
    };
    let collected = collect(&world, &world, by_time).await.unwrap();
    assert_eq!((collected.revisions, collected.more), (2, true));

    // A short last chunk is the end, not a limit.
    let collected = world.pass().await.unwrap();
    assert_eq!((collected.revisions, collected.more), (1, false));
    assert_eq!(world.objects.lock().unwrap().len(), 0);
}

/// The oldest go first, so a chunk of held revisions never keeps the overdue
/// ones from being reached.
#[tokio::test]
async fn the_longest_finished_are_collected_first() {
    let world = World::default();
    let ws = Uuid::new_v4();
    let newer = world.revision(ws, 40, false, &[]);
    let oldest = world.revision(ws, 300, false, &[]);
    let older = world.revision(ws, 100, false, &[]);

    let first: Vec<Uuid> = RevisionLedger::collectable(&world, 2)
        .await
        .unwrap()
        .iter()
        .map(|c| c.revision_id)
        .collect();

    assert_eq!(first, [oldest, older]);
    assert!(world.has_revision(newer));
}

/// Two collectable revisions that share a key, taken in different chunks: the
/// key goes with the first, because nothing that stays names it.
#[tokio::test]
async fn a_key_shared_by_two_collectable_revisions_goes_with_the_first() {
    let world = World::default();
    let ws = Uuid::new_v4();
    let shared = view(ws, "orders", "v1");
    world.revision(ws, 90, false, &[&shared]);
    world.revision(ws, 60, false, &[&shared]);
    let one_at_a_time = Limits {
        chunk: 1,
        chunks: 1,
        budget: Duration::from_secs(3600),
    };

    let collected = collect(&world, &world, one_at_a_time).await.unwrap();

    assert_eq!((collected.revisions, collected.blobs), (1, 1));
    assert!(!world.has_object(&shared));
    // The second revision's turn deletes a key that is already gone.
    let collected = world.pass().await.unwrap();
    assert_eq!((collected.revisions, collected.blobs), (1, 1));
}

/// No bucket: nothing was uploaded, so the rows go and no key is read.
#[tokio::test]
async fn without_a_bucket_only_the_rows_go() {
    let world = World {
        no_bucket: true,
        ..World::default()
    };
    let ws = Uuid::new_v4();
    let old = world.revision(ws, 90, false, &[&view(ws, "orders", "v1")]);

    let collected = world.pass().await.unwrap();

    assert_eq!((collected.revisions, collected.blobs), (1, 0));
    assert!(!world.has_revision(old));
    assert_eq!(world.events(), ["rows 1"]);
}

#[test]
fn canonical_keys_are_deduplicated_and_ordered() {
    let ws = Uuid::new_v4();
    let (a, b) = (view(ws, "a", "1"), view(ws, "b", "1"));
    let named = |key: &str| NamedKey {
        workspace_id: ws,
        key: key.to_string(),
    };
    let mut expected = vec![a.clone(), b.clone()];
    expected.sort();

    let keys = canonical_keys(vec![named(&b), named(&a), named(&b), named("runtime/x")]);

    assert_eq!(keys, expected);
    let kept: HashSet<String> = [a.clone()].into();
    assert_eq!(unreferenced(keys, &kept), [b]);
}

/// The rule the row delete and the key read share is the retention rule: one
/// statement, so a blob can never be collected under a looser rule than its row.
#[test]
fn every_statement_states_the_one_retention_rule() {
    let rule = collectable_sql();
    assert!(rule.contains(REVISION_IN_USE));
    assert!(rule.contains("r.finished_at IS NOT NULL"));
    assert!(rule.contains("r.finished_at < now() - ($1::bigint * interval '1 second')"));
    assert!(collectable_query().contains(&format!("WHERE {rule}")));
    assert!(collectable_query().contains("ORDER BY r.finished_at"));
    assert!(keys_kept_query().contains(&format!("AND NOT {rule}")));
    assert!(delete_query().contains(&format!("AND {rule}")));
}
