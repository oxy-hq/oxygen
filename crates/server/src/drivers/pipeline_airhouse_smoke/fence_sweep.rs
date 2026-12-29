//! The fence sweep against a real Airhouse (pipelines design §11.12): a
//! deleted app's fence rows go and its data table stays; an app that took
//! the slug keeps its own rows at epoch 0; a fence write that commits while
//! the sweep asks Postgres refuses the sweep's delete, which re-runs from its
//! read; a missing schema is nothing to do; and the whole sweep, from the
//! debt the delete recorded to the debt closed.

use agentic_airway::pages::fence_sweep::{AirhouseFenceSweep, Clear, OwnerCheck};

use super::*;

impl Smoke {
    fn sweeper(&self) -> AirhouseFenceSweep {
        AirhouseFenceSweep::new(&self.dataset, self.dsn.clone())
    }

    /// The fence rows of `pipeline`: `(resource, epoch)`, by resource.
    async fn fence_rows(&self, pipeline: &str) -> Vec<(String, i64)> {
        let c = self.as_loader().await;
        let mut out = Vec::new();
        for m in c
            .simple_query(&format!(
                "SELECT resource, CAST(epoch AS VARCHAR) FROM \"{}\".\"_aw_fence__{pipeline}\" \
                 ORDER BY resource",
                self.dataset
            ))
            .await
            .unwrap()
        {
            if let tokio_postgres::SimpleQueryMessage::Row(r) = m {
                out.push((
                    r.get(0).unwrap().to_string(),
                    r.get(1).unwrap().parse().unwrap(),
                ));
            }
        }
        out
    }

    /// A data table of the app's with one row, which no sweep may touch.
    async fn data_table(&self) {
        // A schema-scoped credential sends one statement per query.
        let c = self.as_loader().await;
        for sql in [
            format!(
                "CREATE TABLE IF NOT EXISTS \"{}\".events (id BIGINT)",
                self.dataset
            ),
            format!("INSERT INTO \"{}\".events VALUES (1)", self.dataset),
        ] {
            try_exec(&c, &sql).await.unwrap();
        }
    }
}

/// Answers the same every time.
struct Fixed(Clear);

#[async_trait]
impl OwnerCheck for Fixed {
    async fn clear_for(&self, _pipeline: &str) -> Result<Clear, String> {
        Ok(self.0)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a real Airhouse and Postgres; see the module docs"]
async fn a_dead_apps_fence_rows_go_and_its_data_stays() {
    let s = Smoke::new("fence-gone").await;
    s.fence()
        .raise(
            "acme",
            &[
                FenceRaise {
                    resource: "events".into(),
                    epoch: 2,
                },
                FenceRaise {
                    resource: "users".into(),
                    epoch: 0,
                },
            ],
            false,
        )
        .await
        .unwrap();
    s.data_table().await;

    let swept = s.sweeper().sweep(&Fixed(Clear::All)).await.unwrap();
    eprintln!("first sweep: {swept:?}");
    assert_eq!(swept.len(), 1);
    assert_eq!((swept[0].pipeline.as_str(), swept[0].deleted), ("acme", 2));
    assert!(s.fence_rows("acme").await.is_empty());
    assert!(
        s.table_exists(&s.dataset, "_aw_fence__acme").await,
        "the fence table stays"
    );
    assert_eq!(s.count("events").await, 1, "the data table is untouched");

    let again = s.sweeper().sweep(&Fixed(Clear::All)).await.unwrap();
    assert_eq!(again[0].deleted, 0, "a second sweep deletes nothing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a real Airhouse and Postgres; see the module docs"]
async fn an_app_that_took_the_slug_keeps_its_rows_at_zero() {
    let s = Smoke::new("fence-reused").await;
    s.fence()
        .raise(
            "acme",
            &[
                FenceRaise {
                    resource: "events".into(),
                    epoch: 3,
                },
                FenceRaise {
                    resource: "users".into(),
                    epoch: 0,
                },
            ],
            false,
        )
        .await
        .unwrap();

    let swept = s
        .sweeper()
        .sweep(&Fixed(Clear::AboveEpochZero))
        .await
        .unwrap();
    eprintln!("sweep: {swept:?}");
    assert_eq!(swept[0].deleted, 1);
    assert_eq!(s.fence_rows("acme").await, vec![("users".to_string(), 0)]);

    let kept = s.sweeper().sweep(&Fixed(Clear::Keep)).await.unwrap();
    assert_eq!(kept[0].deleted, 0);
    assert_eq!(s.fence_rows("acme").await, vec![("users".to_string(), 0)]);
}

/// The first time it is asked, a new app's reset raises the fence and
/// commits, between the sweep's read and its delete; from then on it answers
/// as the host would once it sees that reset: keep.
struct RaiseWhileAsked {
    fence: AirhouseFence,
    asked: Mutex<u32>,
}

#[async_trait]
impl OwnerCheck for RaiseWhileAsked {
    async fn clear_for(&self, pipeline: &str) -> Result<Clear, String> {
        let first = {
            let mut asked = self.asked.lock().unwrap();
            *asked += 1;
            *asked == 1
        };
        if !first {
            return Ok(Clear::Keep);
        }
        self.fence
            .raise(
                pipeline,
                &[FenceRaise {
                    resource: "events".into(),
                    epoch: 9,
                }],
                false,
            )
            .await?;
        Ok(Clear::All)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a real Airhouse and Postgres; see the module docs"]
async fn a_fence_write_while_the_sweep_asks_refuses_its_delete() {
    let s = Smoke::new("fence-race").await;
    s.fence()
        .raise(
            "acme",
            &[FenceRaise {
                resource: "events".into(),
                epoch: 2,
            }],
            false,
        )
        .await
        .unwrap();
    let check = RaiseWhileAsked {
        fence: s.fence(),
        asked: Mutex::new(0),
    };
    let swept = s.sweeper().sweep(&check).await.unwrap();
    eprintln!("sweep: {swept:?}, asked {}", check.asked.lock().unwrap());
    assert_eq!(
        *check.asked.lock().unwrap(),
        2,
        "the first attempt was refused and the sweep re-ran from its read"
    );
    assert_eq!((swept[0].clear, swept[0].deleted), (Clear::Keep, 0));
    assert_eq!(
        s.fence_rows("acme").await,
        vec![("events".to_string(), 9)],
        "the raise survives"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a real Airhouse and Postgres; see the module docs"]
async fn a_schema_that_is_not_there_is_nothing_to_do() {
    let s = Smoke::new("fence-none").await;
    let swept = s.sweeper().sweep(&Fixed(Clear::All)).await.unwrap();
    assert!(swept.is_empty());
    assert!(
        !s.table_exists(&s.dataset, "_aw_fence__acme").await,
        "the sweep creates nothing"
    );
}

/// The delete path and the periodic sweep, end to end: the debt the delete
/// records from the app's runs, past its grace, clears the fence and closes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a real Airhouse and Postgres; see the module docs"]
async fn the_sweep_clears_a_recorded_debt_and_closes_it() {
    let s = Smoke::new("fence-debt").await;
    s.fence()
        .raise(
            "acme",
            &[FenceRaise {
                resource: "events".into(),
                epoch: 4,
            }],
            false,
        )
        .await
        .unwrap();
    use sea_orm::ConnectionTrait as _;
    s.db.execute_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO pipeline_runs \
           (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, epochs_at_start) \
         VALUES ($1, $2, $3, 'production', 'acme', 'reset', 'manual', 'succeeded', '{}'::jsonb)",
        [Uuid::new_v4().into(), s.workspace_id.into(), s.app_id.into()],
    ))
    .await
    .unwrap();
    assert!(
        agentic_runtime::pipeline_fence_store::record_owed_in(
            &s.db,
            s.workspace_id,
            s.app_id,
            &s.dsn.app_slug
        )
        .await
        .unwrap()
    );
    assert_eq!(
        super::super::pipeline_fence_sweep::sweep(&s.db).await,
        0,
        "not due inside the grace period"
    );
    assert_eq!(s.fence_rows("acme").await.len(), 1);

    s.db.execute_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE pipeline_fence_debts SET next_attempt_at = now() WHERE app_id = $1",
        [s.app_id.into()],
    ))
    .await
    .unwrap();
    assert_eq!(super::super::pipeline_fence_sweep::sweep(&s.db).await, 1);
    assert!(s.fence_rows("acme").await.is_empty());
    let closed =
        s.db.query_one_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT cleared_at IS NOT NULL AS c FROM pipeline_fence_debts WHERE app_id = $1",
            [s.app_id.into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get::<bool>("", "c")
        .unwrap();
    assert!(closed, "the debt is closed");
}

impl Smoke {
    async fn sql(&self, sql: &str, values: Vec<sea_orm::Value>) {
        use sea_orm::ConnectionTrait as _;
        self.db
            .execute_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                sql,
                values,
            ))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// A deleted app of this slug: a run of pipeline `acme` and its debt,
    /// deleted `hours_ago` and due now.
    async fn dead_app(&self, app_id: Uuid, hours_ago: i64) {
        self.sql(
            "INSERT INTO pipeline_runs \
               (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, \
                epochs_at_start) \
             VALUES ($1, $2, $3, 'production', 'acme', 'reset', 'manual', 'succeeded', '{}'::jsonb)",
            vec![Uuid::new_v4().into(), self.workspace_id.into(), app_id.into()],
        )
        .await;
        agentic_runtime::pipeline_fence_store::record_owed_in(
            &self.db,
            self.workspace_id,
            app_id,
            &self.dsn.app_slug,
        )
        .await
        .unwrap();
        self.sql(
            "UPDATE pipeline_fence_debts \
                SET deleted_at = now() - make_interval(hours => $2::int), next_attempt_at = now() \
              WHERE app_id = $1",
            vec![app_id.into(), (hours_ago as i32).into()],
        )
        .await;
    }

    /// A live app of the workspace that took this slug.
    async fn live_app(&self) -> Uuid {
        let id = Uuid::new_v4();
        self.sql(
            "INSERT INTO apps (id, slug, name, org_id, project_id, branch, source_repo, status, \
                               source_type, source_config) \
             SELECT $1, $2, 'taker', w.org_id, w.id, 'main', '', 'active', 'git', '{}'::jsonb \
               FROM workspaces w WHERE w.id = $3",
            vec![
                id.into(),
                self.dsn.app_slug.clone().into(),
                self.workspace_id.into(),
            ],
        )
        .await;
        id
    }

    async fn debt_open(&self, app_id: Uuid) -> bool {
        use sea_orm::ConnectionTrait as _;
        self.db
            .query_one_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "SELECT cleared_at IS NULL AS open FROM pipeline_fence_debts WHERE app_id = $1",
                [app_id.into()],
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get::<bool>("", "open")
            .unwrap()
    }

    async fn raise_events_and_users(&self, events: i64) {
        self.fence()
            .raise(
                "acme",
                &[
                    FenceRaise {
                        resource: "events".into(),
                        epoch: events,
                    },
                    FenceRaise {
                        resource: "users".into(),
                        epoch: 0,
                    },
                ],
                false,
            )
            .await
            .unwrap();
    }
}

/// Through the periodic sweep and real `apps` rows: an app that took the
/// slug and never moved the epoch keeps its row at 0 and loses the dead
/// app's above it; once it has a reset of the pipeline, nothing goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a real Airhouse and Postgres; see the module docs"]
async fn a_live_app_that_took_the_slug_through_the_whole_sweep() {
    let s = Smoke::new("fence-live").await;
    s.raise_events_and_users(3).await;
    let taker = s.live_app().await;
    let first_dead = Uuid::new_v4();
    s.dead_app(first_dead, 25).await;
    assert_eq!(super::super::pipeline_fence_sweep::sweep(&s.db).await, 1);
    assert_eq!(
        s.fence_rows("acme").await,
        vec![("users".to_string(), 0)],
        "the taker's row at 0 stays"
    );

    s.raise_events_and_users(5).await;
    s.sql(
        "INSERT INTO pipeline_runs \
           (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, epochs_at_start) \
         VALUES ($1, $2, $3, 'production', 'acme', 'reset', 'manual', 'failed', '{}'::jsonb)",
        vec![Uuid::new_v4().into(), s.workspace_id.into(), taker.into()],
    )
    .await;
    let second_dead = Uuid::new_v4();
    s.dead_app(second_dead, 25).await;
    assert_eq!(super::super::pipeline_fence_sweep::sweep(&s.db).await, 1);
    assert_eq!(
        s.fence_rows("acme").await,
        vec![("events".to_string(), 5), ("users".to_string(), 0)],
        "a taker that reset the pipeline keeps its fence"
    );
}

/// An app that took the slug and was deleted in turn, still inside its
/// grace period: the older debt waits, open, and clears once that grace is
/// over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a real Airhouse and Postgres; see the module docs"]
async fn a_second_deleted_app_in_its_grace_makes_the_sweep_wait() {
    let s = Smoke::new("fence-wait").await;
    s.raise_events_and_users(3).await;
    let older = Uuid::new_v4();
    let newer = Uuid::new_v4();
    s.dead_app(older, 30).await;
    s.dead_app(newer, 1).await;
    s.sql(
        "UPDATE pipeline_fence_debts SET next_attempt_at = now() + interval '1 day' \
          WHERE app_id = $1",
        vec![newer.into()],
    )
    .await;
    assert_eq!(super::super::pipeline_fence_sweep::sweep(&s.db).await, 0);
    assert!(s.debt_open(older).await, "the older debt waits, open");
    assert_eq!(s.fence_rows("acme").await.len(), 2, "nothing went");

    s.sql(
        "UPDATE pipeline_fence_debts SET deleted_at = now() - interval '25 hours' \
          WHERE app_id = $1",
        vec![newer.into()],
    )
    .await;
    s.sql(
        "UPDATE pipeline_fence_debts SET next_attempt_at = now() WHERE app_id = $1",
        vec![older.into()],
    )
    .await;
    assert_eq!(super::super::pipeline_fence_sweep::sweep(&s.db).await, 1);
    assert!(!s.debt_open(older).await);
    assert!(s.fence_rows("acme").await.is_empty());
}
