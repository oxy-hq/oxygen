//! The build store over Postgres (plan 5, Task 5): publish points staging at a new build and
//! queues its gate in one transaction, a gate pass stamps staging only while it still points
//! at that build, and promote moves production only to a build the gate passed.

use super::support::{self, Definition, WORLD_YAML};
use agentic_core::delegation::TaskSpec;
use agentic_core::run_queue::{NewRootRun, RequeuedRoot, RunQueue, RunQueueError};
use agentic_core::task_queue::{DedupeKey, Enqueued};
use axum::http::HeaderMap;
use axum::response::Response;
use oxy_airdynamic::gate::{GateFailure, GateReport};
use oxy_airdynamic::ports::control::{ClaimOutcome, ModuleBuild, RunLedger};
use oxy_airdynamic::testkit::{WORLD, job};
use oxy_airdynamic_wire::world::{parse_world, schema_hash};
use oxy_api_airdynamic::builds::{
    self, BuildError, MAX_MODULE_BYTES, PublishBuild, Published, Publisher,
};
use oxy_api_airdynamic::gate_task::{AIRDYNAMIC_GATE_SOURCE_TYPE, GatePayload};
use oxy_api_airdynamic::{PostgresRunLedger, store_key};
use oxy_authz::Caller;
use oxy_decision_wire::listing::Listing;
use oxy_surface_core::decision_ports::{AppCaller, DecisionApps, ViewerStanding};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, FromQueryResult};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const MODULE: &str = "export function observe(rows, cx) { return rows; }";

/// The build store's side of `DecisionApps`: what was put and deleted where. Nothing else is
/// called.
#[derive(Default)]
struct FakeApps {
    puts: Mutex<Vec<(Uuid, String, Vec<(String, Vec<u8>)>)>>,
    deletes: Mutex<Vec<(Uuid, String)>>,
    /// Every put fails, as a store with no bucket on a multi-replica deployment does.
    failing: AtomicBool,
}

#[async_trait::async_trait]
impl DecisionApps for FakeApps {
    async fn gate(&self, _: &HeaderMap, _: Uuid) -> Result<AppCaller, Response> {
        unreachable!("the build store opens no app")
    }

    async fn may_publish(&self, _: &DatabaseConnection, _: &Caller, _: Uuid) -> bool {
        unreachable!("authority is the routes' to check")
    }

    async fn may_open(
        &self,
        _: &DatabaseConnection,
        _: &Caller,
        _: &entity::apps::Model,
    ) -> Result<bool, DbErr> {
        unreachable!("the build store opens no app")
    }

    async fn may_open_non_production(&self, _: &Caller, _: &entity::apps::Model) -> bool {
        unreachable!("the build store opens no app")
    }

    fn is_valid_build_id(&self, _: &str) -> bool {
        unreachable!("the build id is the row's UUID")
    }

    async fn put_build(
        &self,
        app_id: Uuid,
        build_id: &str,
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<String, String> {
        if self.failing.load(Ordering::SeqCst) {
            return Err("no build store bucket".into());
        }
        self.puts
            .lock()
            .unwrap()
            .push((app_id, build_id.to_owned(), files));
        Ok(format!("builds/{app_id}/{build_id}"))
    }

    async fn delete_build(&self, app_id: Uuid, build_id: &str) -> Result<(), String> {
        self.deletes
            .lock()
            .unwrap()
            .push((app_id, build_id.to_owned()));
        Ok(())
    }

    async fn listings(
        &self,
        _: &DatabaseConnection,
        _: Uuid,
        _: &str,
    ) -> Result<BTreeMap<String, Vec<Listing>>, DbErr> {
        unreachable!("no listings")
    }

    async fn viewer_standing(
        &self,
        _: &DatabaseConnection,
        _: Uuid,
        _: &Caller,
        _: Uuid,
        _: Option<Uuid>,
    ) -> ViewerStanding {
        unreachable!("no viewers")
    }
}

/// Records each keyed submit; queues every one, or refuses every one when `failing`.
#[derive(Default)]
struct FakeQueue {
    submitted: Mutex<Vec<(NewRootRun, DedupeKey)>>,
    failing: AtomicBool,
}

#[async_trait::async_trait]
impl RunQueue<DatabaseTransaction> for FakeQueue {
    async fn submit_root(
        &self,
        _: &DatabaseTransaction,
        _: NewRootRun,
    ) -> Result<(), RunQueueError> {
        unreachable!("the gate is keyed")
    }

    async fn submit_root_once(
        &self,
        _: &DatabaseTransaction,
        run: NewRootRun,
        key: &DedupeKey,
    ) -> Result<Enqueued, RunQueueError> {
        assert!(key.refusal(&run.spec).is_none(), "the key fits the spec");
        if self.failing.load(Ordering::SeqCst) {
            return Err(RunQueueError {
                run_id: run.run_id,
                source: Box::new(DbErr::Custom("the queue is down".into())),
            });
        }
        self.submitted.lock().unwrap().push((run, key.clone()));
        Ok(Enqueued::Queued)
    }

    async fn resubmit_root(
        &self,
        _: &DatabaseTransaction,
        _: RequeuedRoot,
    ) -> Result<(), RunQueueError> {
        unreachable!("nothing is requeued")
    }

    async fn cancel_queued(&self, _: &DatabaseTransaction, _: &str) -> Result<u64, RunQueueError> {
        unreachable!("nothing is cancelled")
    }
}

struct World {
    db: DatabaseConnection,
    ws: Uuid,
    apps: FakeApps,
    queue: FakeQueue,
    who: Publisher,
}

impl World {
    /// A workspace serving a revision that compiles [`WORLD_YAML`].
    async fn new() -> Self {
        let db = support::db().await;
        let ws = Uuid::new_v4();
        let rev = support::promoted(&db, ws).await;
        let hash = schema_hash(&parse_world(WORLD_YAML).expect("parse"));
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
        let who = Publisher {
            workspace_id: ws,
            user_id: Uuid::new_v4(),
        };
        Self {
            db,
            ws,
            apps: FakeApps::default(),
            queue: FakeQueue::default(),
            who,
        }
    }

    async fn publish_file(
        &self,
        world_file: &str,
        module: String,
    ) -> Result<Published, BuildError> {
        let req = PublishBuild {
            world_file: world_file.to_owned(),
            module,
            commit_sha: Some("abc123".into()),
        };
        builds::publish(&self.db, &self.apps, &self.queue, &self.who, req).await
    }

    async fn publish(&self) -> Uuid {
        self.publish_file(WORLD_YAML, MODULE.into())
            .await
            .expect("publish")
            .build
    }

    async fn env(&self, environment: &str) -> Option<EnvRow> {
        EnvRow::find_by_statement(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT build_id, \
                 (extract(epoch FROM served_at) * 1000000)::bigint AS served_at_us \
             FROM airdynamic_environments \
             WHERE workspace_id = $1 AND world = $2 AND environment = $3",
            vec![self.ws.into(), WORLD.into(), environment.into()],
        ))
        .one(&self.db)
        .await
        .expect("read the environment")
    }

    async fn build_count(&self) -> usize {
        builds::list(&self.db, self.ws, WORLD)
            .await
            .expect("list")
            .len()
    }
}

#[derive(Debug, PartialEq, Eq, FromQueryResult)]
struct EnvRow {
    build_id: Uuid,
    served_at_us: Option<i64>,
}

/// 2026-12-22T00:00:00.123456Z, in microseconds: a stamp with every digit significant.
const GATE_AT: i64 = 1_766_361_600_123_456;

fn report(passed: bool) -> GateReport {
    GateReport {
        passed,
        at: GATE_AT,
        steps: [100, 156],
        rows: 56,
        failures: match passed {
            true => vec![],
            false => vec![GateFailure {
                export: "observe".into(),
                why: "threw at row 3 (step 13)".into(),
            }],
        },
    }
}

#[tokio::test]
async fn publish_points_staging_and_queues_the_gate() {
    let w = World::new().await;
    let published = w
        .publish_file(WORLD_YAML, MODULE.into())
        .await
        .expect("publish");
    let build = published.build;
    let hash = schema_hash(&parse_world(WORLD_YAML).unwrap());
    assert_eq!(published.schema_hash, hex::encode(hash));
    assert!(published.matches_compiled, "the file is the compiled one");

    let rows = builds::list(&w.db, w.ws, WORLD).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].build, build);
    assert_eq!(rows[0].environments, vec!["staging".to_string()]);
    assert_eq!(rows[0].gate, None);
    assert_eq!(rows[0].commit_sha.as_deref(), Some("abc123"));
    assert_eq!(rows[0].created_by, Some(w.who.user_id));
    assert_eq!(
        w.env("staging").await,
        Some(EnvRow {
            build_id: build,
            served_at_us: None
        })
    );
    assert_eq!(w.env("production").await, None);

    let puts = w.apps.puts.lock().unwrap();
    assert_eq!(puts.len(), 1);
    assert_eq!(puts[0].0, store_key(w.ws, WORLD));
    assert_eq!(puts[0].1, build.to_string());
    assert_eq!(
        puts[0].2,
        vec![("world.js".to_string(), MODULE.as_bytes().to_vec())]
    );

    let submitted = w.queue.submitted.lock().unwrap();
    assert_eq!(submitted.len(), 1, "one gate task");
    let (run, key) = &submitted[0];
    assert_eq!(run.source_type, AIRDYNAMIC_GATE_SOURCE_TYPE);
    assert_eq!(run.workspace_id, w.ws);
    let payload = GatePayload {
        workspace_id: w.ws,
        world: WORLD.into(),
        build,
    };
    let TaskSpec::Custom {
        kind,
        payload: sent,
    } = &run.spec
    else {
        panic!("a custom task: {:?}", run.spec)
    };
    assert_eq!(kind, AIRDYNAMIC_GATE_SOURCE_TYPE);
    assert_eq!(*sent, serde_json::to_value(&payload).unwrap());
    let expected = DedupeKey::for_spec(&run.spec, &[&w.ws.to_string(), WORLD, &build.to_string()]);
    assert_eq!(*key, expected, "keyed [ws, world, build]");
}

/// A world file that differs from the compiled one still publishes, flagged.
#[tokio::test]
async fn publish_answers_matches_compiled_false_on_a_changed_world() {
    let w = World::new().await;
    let changed = WORLD_YAML.replace("support: [0, .inf]", "support: [0, 1000]");
    let published = w.publish_file(&changed, MODULE.into()).await.unwrap();
    assert!(!published.matches_compiled);
}

#[tokio::test]
async fn publish_twice_keeps_both_builds() {
    let w = World::new().await;
    let first = w.publish().await;
    let second = w.publish().await;
    assert_ne!(first, second);

    let rows = builds::list(&w.db, w.ws, WORLD).await.unwrap();
    let ids: Vec<Uuid> = rows.iter().map(|r| r.build).collect();
    assert_eq!(ids, vec![second, first], "newest first");
    assert_eq!(rows[0].environments, vec!["staging".to_string()]);
    assert!(rows[1].environments.is_empty());
    assert_eq!(w.env("staging").await.unwrap().build_id, second);
    assert_eq!(
        w.queue.submitted.lock().unwrap().len(),
        2,
        "a gate per build"
    );
}

#[tokio::test]
async fn publish_refuses_an_exact_world() {
    let w = World::new().await;
    let exact = WORLD_YAML.replace("module: ./contract_world.world.ts", "observe: exact");
    let err = w.publish_file(&exact, MODULE.into()).await.unwrap_err();
    assert!(matches!(err, BuildError::NoModule), "{err:?}");
    assert_nothing_written(&w).await;
}

#[tokio::test]
async fn publish_refuses_a_list_param() {
    let w = World::new().await;
    let listed = WORLD_YAML.replace(
        "stages:",
        "params:\n  closed_dates: [2026-12-25, 2027-01-01]\nstages:",
    );
    let err = w.publish_file(&listed, MODULE.into()).await.unwrap_err();
    let BuildError::Invalid(why) = &err else {
        panic!("invalid: {err:?}")
    };
    assert!(why.contains("closed_dates"), "{why}");
    assert!(why.contains("number, string or boolean"), "{why}");
    assert_nothing_written(&w).await;
}

#[tokio::test]
async fn publish_refuses_9_mib() {
    let w = World::new().await;
    let module = "x".repeat(9 * 1024 * 1024);
    assert!(module.len() > MAX_MODULE_BYTES);
    let err = w.publish_file(WORLD_YAML, module).await.unwrap_err();
    assert!(matches!(err, BuildError::TooLarge), "{err:?}");
    assert_nothing_written(&w).await;
}

/// A module the store refuses leaves no build row behind, and no pointer or gate.
#[tokio::test]
async fn publish_deletes_the_build_when_its_module_cannot_be_stored() {
    let w = World::new().await;
    w.apps.failing.store(true, Ordering::SeqCst);
    let err = w.publish_file(WORLD_YAML, MODULE.into()).await.unwrap_err();
    assert!(matches!(err, BuildError::Store(_)), "{err:?}");
    assert_nothing_written(&w).await;
}

/// A gate that cannot be queued rolls the pointer back, and the build row and its stored
/// module go with it: staging still names the build before.
#[tokio::test]
async fn publish_cleans_up_when_the_gate_cannot_be_queued() {
    let w = World::new().await;
    let before = w.publish().await;
    w.queue.failing.store(true, Ordering::SeqCst);
    let err = w.publish_file(WORLD_YAML, MODULE.into()).await.unwrap_err();
    assert!(matches!(err, BuildError::Store(_)), "{err:?}");

    assert_eq!(w.env("staging").await.unwrap().build_id, before);
    let ids: Vec<Uuid> = (builds::list(&w.db, w.ws, WORLD).await.unwrap())
        .iter()
        .map(|r| r.build)
        .collect();
    assert_eq!(ids, vec![before], "the new build's row is gone");
    let puts = w.apps.puts.lock().unwrap();
    let (key, stored, _) = puts.last().expect("the new module was stored");
    assert_ne!(*stored, before.to_string());
    assert_eq!(
        *w.apps.deletes.lock().unwrap(),
        vec![(*key, stored.clone())],
        "and deleted again"
    );
}

/// Once staging points at the build and its gate is queued, the publish has happened: a
/// failed read of the compiled world answers `matches_compiled: false`, not an error.
#[tokio::test]
async fn publish_answers_after_commit_when_the_compiled_read_fails() {
    let w = World::new().await;
    // This test's database is its own: the compiled read is the only reader of this table.
    support::exec(&w.db, "DROP TABLE airdynamic_definitions", vec![]).await;
    let published = w.publish_file(WORLD_YAML, MODULE.into()).await.unwrap();
    assert!(!published.matches_compiled);
    assert_eq!(w.env("staging").await.unwrap().build_id, published.build);
    assert_eq!(
        w.queue.submitted.lock().unwrap().len(),
        1,
        "the gate is queued"
    );
    assert!(w.apps.deletes.lock().unwrap().is_empty());
}

async fn assert_nothing_written(w: &World) {
    assert_eq!(w.build_count().await, 0);
    assert_eq!(w.env("staging").await, None);
    assert!(w.apps.puts.lock().unwrap().is_empty());
    assert!(w.apps.deletes.lock().unwrap().is_empty());
    assert!(w.queue.submitted.lock().unwrap().is_empty());
}

#[tokio::test]
async fn promote_refuses_an_unpassed_build() {
    let w = World::new().await;
    let build = w.publish().await;

    // The gate has not run.
    let err = builds::promote(&w.db, w.ws, WORLD, None).await.unwrap_err();
    assert!(matches!(err, BuildError::NotServed), "{err:?}");
    let err = builds::promote(&w.db, w.ws, WORLD, Some(build))
        .await
        .unwrap_err();
    assert!(matches!(err, BuildError::NotServed), "{err:?}");

    // The gate failed.
    builds::record_gate(&w.db, build, &report(false))
        .await
        .unwrap();
    let err = builds::promote(&w.db, w.ws, WORLD, None).await.unwrap_err();
    assert!(matches!(err, BuildError::NotServed), "{err:?}");
    assert_eq!(w.env("production").await, None, "nothing moved");
    assert_eq!(w.env("staging").await.unwrap().served_at_us, None);

    let rows = builds::list(&w.db, w.ws, WORLD).await.unwrap();
    assert_eq!(rows[0].gate, Some(report(false)));
}

#[tokio::test]
async fn promote_refuses_an_unknown_or_foreign_build() {
    let w = World::new().await;
    // No staging yet.
    let err = builds::promote(&w.db, w.ws, WORLD, None).await.unwrap_err();
    assert!(matches!(err, BuildError::NotFound), "{err:?}");

    // A passed build of this world cannot be promoted from another workspace or world.
    let build = w.publish().await;
    builds::record_gate(&w.db, build, &report(true))
        .await
        .unwrap();
    let other_ws = Uuid::new_v4();
    let err = builds::promote(&w.db, other_ws, WORLD, Some(build))
        .await
        .unwrap_err();
    assert!(matches!(err, BuildError::NotFound), "{err:?}");
    let err = builds::promote(&w.db, w.ws, "another_world", Some(build))
        .await
        .unwrap_err();
    assert!(matches!(err, BuildError::NotFound), "{err:?}");
    assert_eq!(w.env("production").await, None);
}

#[tokio::test]
async fn promote_moves_production_after_a_pass() {
    let w = World::new().await;
    let build = w.publish().await;
    builds::record_gate(&w.db, build, &report(true))
        .await
        .unwrap();
    assert_eq!(
        w.env("staging").await,
        Some(EnvRow {
            build_id: build,
            served_at_us: Some(GATE_AT)
        }),
        "the pass stamps staging"
    );

    let promoted = builds::promote(&w.db, w.ws, WORLD, None).await.unwrap();
    assert_eq!(promoted, build);
    assert_eq!(
        w.env("production").await,
        Some(EnvRow {
            build_id: build,
            served_at_us: Some(GATE_AT)
        }),
        "served_at is the gate's at"
    );
    let rows = builds::list(&w.db, w.ws, WORLD).await.unwrap();
    assert_eq!(
        rows[0].environments,
        vec!["production".to_string(), "staging".to_string()]
    );
}

#[tokio::test]
async fn promote_an_older_passed_build_after_staging_moved() {
    let w = World::new().await;
    let older = w.publish().await;
    builds::record_gate(&w.db, older, &report(true))
        .await
        .unwrap();
    let newer = w.publish().await;
    assert_eq!(w.env("staging").await.unwrap().build_id, newer);

    // Staging's build has not passed; the older one has.
    let err = builds::promote(&w.db, w.ws, WORLD, None).await.unwrap_err();
    assert!(matches!(err, BuildError::NotServed), "{err:?}");
    let promoted = builds::promote(&w.db, w.ws, WORLD, Some(older))
        .await
        .unwrap();
    assert_eq!(promoted, older);
    assert_eq!(w.env("production").await.unwrap().build_id, older);
    assert_eq!(
        w.env("staging").await.unwrap().build_id,
        newer,
        "staging stays"
    );
}

/// A rollback across a world change: build A passed under the old world file, the file
/// changed and build B of it is in production. Promoting A again would make every score run
/// fail `BuildMismatch`, so it is refused and production stays on B.
#[tokio::test]
async fn promote_refuses_a_build_whose_schema_no_longer_matches() {
    let w = World::new().await;
    let a = w.publish().await;
    builds::record_gate(&w.db, a, &report(true)).await.unwrap();
    builds::promote(&w.db, w.ws, WORLD, Some(a)).await.unwrap();

    // The world file changes and compiles at a new promoted revision.
    let changed = WORLD_YAML.replace("support: [0, .inf]", "support: [0, 1000]");
    let rev = support::revision(&w.db, w.ws).await;
    support::define(
        &w.db,
        Definition {
            ws: w.ws,
            rev,
            world: WORLD,
            source: &changed,
            schema_hash: hex::encode(schema_hash(&parse_world(&changed).unwrap())),
        },
    )
    .await;
    support::promote(&w.db, w.ws, rev).await;
    let b = w.publish_file(&changed, MODULE.into()).await.unwrap();
    assert!(b.matches_compiled);
    builds::record_gate(&w.db, b.build, &report(true))
        .await
        .unwrap();
    builds::promote(&w.db, w.ws, WORLD, None).await.unwrap();

    let err = builds::promote(&w.db, w.ws, WORLD, Some(a))
        .await
        .unwrap_err();
    assert!(matches!(err, BuildError::BuildMismatch), "{err:?}");
    assert_eq!(w.env("production").await.unwrap().build_id, b.build);
}

#[tokio::test]
async fn a_late_gate_pass_does_not_stamp_a_newer_staging() {
    let w = World::new().await;
    let older = w.publish().await;
    let newer = w.publish().await;

    builds::record_gate(&w.db, older, &report(true))
        .await
        .unwrap();
    assert_eq!(
        w.env("staging").await,
        Some(EnvRow {
            build_id: newer,
            served_at_us: None
        }),
        "the newer staging stays unstamped"
    );
    let rows = builds::list(&w.db, w.ws, WORLD).await.unwrap();
    let older_row = rows.iter().find(|r| r.build == older).unwrap();
    assert_eq!(
        older_row.gate,
        Some(report(true)),
        "the verdict is still the build's"
    );
}

/// The ledger's production-build query, over rows publish and promote wrote.
#[tokio::test]
async fn production_build_reads_the_promoted_build() {
    let w = World::new().await;
    let build = w.publish().await;
    builds::record_gate(&w.db, build, &report(true))
        .await
        .unwrap();
    builds::promote(&w.db, w.ws, WORLD, None).await.unwrap();
    // A newer staging build does not change what production runs.
    w.publish().await;

    let ledger = PostgresRunLedger::new(w.db.clone());
    let ClaimOutcome::Claimed(claim) = ledger.claim(&job(w.ws)).await.expect("claim") else {
        panic!("busy")
    };
    assert_eq!(
        claim.build,
        Some(ModuleBuild {
            id: Arc::from(build.to_string()),
            schema_hash: schema_hash(&parse_world(WORLD_YAML).unwrap()),
            store_key: Some(store_key(w.ws, WORLD)),
        })
    );
}
