//! The drop holds no transaction across its Airhouse DDL (gap G1), and a write
//! to the key still cannot get in while it runs: the drop holds the key's
//! advisory lock (`registry::key_lock`) as a session lock, and the writes that
//! let a claim go (`registry::touch_key`, `registry::ensure_schema`'s re-arm)
//! take it as a transaction lock first.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use airhouse::preview_sql::PreviewNamespace;
use async_trait::async_trait;
use oxy_previews::ddl::{OpenSchemaDropper, PreviewDdlError, Relation, SchemaDropper};
use oxy_previews::ddl_duckdb::DuckDbDroppers;
use oxy_previews::registry;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait};
use tokio::sync::Notify;
use uuid::Uuid;

use super::done_metadata;
use super::fixture::{Fx, TTL, setup};

/// Writers of `key` waiting for its lock (a bigint advisory key shows its high
/// half in `classid` and its low half in `objid`, `objsubid` 1).
const WAITERS_SQL: &str = "\
    SELECT count(*)::bigint AS n FROM pg_locks \
    WHERE locktype = 'advisory' AND NOT granted AND objsubid = 1 \
      AND ((classid::bigint << 32) | objid::bigint) = hashtextextended($1, 0)";

/// What the drop looked like from outside while its DDL ran.
#[derive(Default)]
struct Seen {
    /// Another session could lock the schema's registry row: no row lock held.
    row_free: AtomicBool,
    /// Another session could not take the key's lock: the drop holds it.
    key_held: AtomicBool,
}

/// Stops the drop in its first Airhouse call (`list_relations`), after looking
/// at the database from another session, until the test lets it go.
struct Gate {
    db: DatabaseConnection,
    ws: Uuid,
    key_lock: String,
    seen: Arc<Seen>,
    entered: Arc<Notify>,
    go: Arc<Notify>,
    inner: DuckDbDroppers,
}

struct GatedDropper {
    db: DatabaseConnection,
    ws: Uuid,
    key_lock: String,
    seen: Arc<Seen>,
    entered: Arc<Notify>,
    go: Arc<Notify>,
    inner: Box<dyn SchemaDropper>,
}

impl OpenSchemaDropper for Gate {
    fn open(&self, ws: Uuid, ns: &PreviewNamespace) -> Box<dyn SchemaDropper> {
        Box::new(GatedDropper {
            db: self.db.clone(),
            ws: self.ws,
            key_lock: self.key_lock.clone(),
            seen: self.seen.clone(),
            entered: self.entered.clone(),
            go: self.go.clone(),
            inner: self.inner.open(ws, ns),
        })
    }
}

impl GatedDropper {
    async fn look(&self, schema: &str) {
        let txn = self.db.begin().await.unwrap();
        let row = txn
            .query_one_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT 1 AS one FROM workspace_preview_schemas \
                 WHERE workspace_id = $1 AND schema_name = $2 FOR UPDATE NOWAIT",
                [self.ws.into(), schema.into()],
            ))
            .await;
        txn.rollback().await.unwrap();
        self.seen.row_free.store(row.is_ok(), Ordering::SeqCst);

        let txn = self.db.begin().await.unwrap();
        let got: bool = txn
            .query_one_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0)) AS got",
                [self.key_lock.clone().into()],
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get("", "got")
            .unwrap();
        txn.rollback().await.unwrap();
        self.seen.key_held.store(!got, Ordering::SeqCst);
    }
}

#[async_trait]
impl SchemaDropper for GatedDropper {
    async fn list_relations(&self, schema: &str) -> Result<Vec<Relation>, PreviewDdlError> {
        self.look(schema).await;
        self.entered.notify_one();
        self.go.notified().await;
        self.inner.list_relations(schema).await
    }

    async fn drop_relation(
        &self,
        schema: &str,
        relation: &Relation,
    ) -> Result<(), PreviewDdlError> {
        self.inner.drop_relation(schema, relation).await
    }

    async fn drop_schema(&self, schema: &str) -> Result<(), PreviewDdlError> {
        self.inner.drop_schema(schema).await
    }
}

/// Wait (a condition, bounded) until a writer queues on the key's lock.
async fn until_a_writer_waits(fx: &Fx, key_lock: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while fx.count(WAITERS_SQL, vec![key_lock.into()]).await == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the write never queued on the key's lock"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// While the drop's DDL runs, its rows are not locked and no transaction of
/// its is open, but it holds the key's lock; a run starting on the key then
/// waits for the drop instead of releasing its claim mid-way, and finds the
/// schema dropped. The preview's next write creates it again.
#[tokio::test]
async fn a_write_during_a_drop_waits_for_it_and_starts_over() {
    let fx = setup().await;
    let schema = fx.ensure("toast_pos").await;
    fx.duck_exec(&format!("CREATE TABLE {schema}.orders (id INT)"));
    fx.record("toast_pos", &["orders"]).await;
    let claims = fx.sweep_after(73).await;
    assert_eq!(claims.len(), 1);

    let key_lock = registry::key_lock(fx.ws, fx.key());
    let seen = Arc::new(Seen::default());
    let (entered, go) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let gate = Arc::new(Gate {
        db: fx.db.clone(),
        ws: fx.ws,
        key_lock: key_lock.clone(),
        seen: seen.clone(),
        entered: entered.clone(),
        go: go.clone(),
        inner: DuckDbDroppers {
            conn: fx.duck.clone(),
        },
    });

    let writer = async {
        entered.notified().await;
        let (db, ws, key) = (fx.db.clone(), fx.ws, fx.key().to_string());
        let touch = tokio::spawn(async move { registry::touch_key(&db, ws, &key, TTL).await });
        until_a_writer_waits(&fx, &key_lock).await;
        let row = fx.row(&schema).await;
        assert_eq!(
            row.drop_run_id.as_deref(),
            Some(claims[0].run_id.as_str()),
            "the waiting write has not let the claim go"
        );
        go.notify_one();
        touch.await.unwrap().unwrap()
    };
    let (outcome, touched) = tokio::join!(fx.run_drop(gate, &claims[0]), writer);

    assert!(seen.row_free.load(Ordering::SeqCst), "no row lock held");
    assert!(seen.key_held.load(Ordering::SeqCst), "the key's lock held");
    let report = done_metadata(&outcome);
    assert_eq!(report["dropped"][0][0], schema.as_str(), "{report}");
    assert_eq!(touched, 0, "the touch found nothing of the key live");
    assert!(fx.row(&schema).await.dropped_at.is_some());
    assert!(!fx.duck_schemas().contains(&schema));

    fx.ensure("toast_pos").await;
    let row = fx.row(&schema).await;
    assert!(row.dropped_at.is_none() && row.schema_created_at.is_some());
    assert!(fx.duck_schemas().contains(&schema));
}

/// The drop lets the key's lock go when it is done, so the key's writes go
/// on.
#[tokio::test]
async fn the_drop_releases_the_key_lock() {
    let fx = setup().await;
    fx.ensure("toast_pos").await;
    let claims = fx.sweep_after(73).await;
    done_metadata(&fx.run_drop(fx.droppers(), &claims[0]).await);

    let key_lock = registry::key_lock(fx.ws, fx.key());
    let txn = fx.db.begin().await.unwrap();
    let got: bool = txn
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0)) AS got",
            [key_lock.into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get("", "got")
        .unwrap();
    txn.rollback().await.unwrap();
    assert!(got);
}
