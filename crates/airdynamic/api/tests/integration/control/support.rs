//! A migrated database per test, the rows a claim and a load read, and the Postgres
//! [`LedgerProbe`].

use migration::Migrator;
use oxy_airdynamic::AirdynamicMigrator;
use oxy_airdynamic::batch::TargetId;
use oxy_airdynamic::ports::control::ScoreJob;
use oxy_airdynamic::ports::store::RunRef;
use oxy_airdynamic::rows::CheckSummary;
use oxy_airdynamic::testkit::LedgerProbe;
use oxy_airdynamic_wire::codes::CheckCode;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, FromQueryResult, Statement};
use sea_orm_migration::MigratorTrait;
use std::sync::Arc;
use uuid::Uuid;

/// A module world small enough to read, named like the contract's `WORLD`.
pub const WORLD_YAML: &str = r#"
name: contract_world
module: ./contract_world.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  coverage: [0.8]
  horizons: [1]
"#;

/// A fresh database with the central and Airdynamic migrations applied.
pub async fn db() -> DatabaseConnection {
    let url = oxy_test_utils::containers::fresh_db_url("airdynamic_control").await;
    let db = oxy_test_utils::containers::connect(&url).await;
    Migrator::up(&db, None).await.expect("central migrator");
    AirdynamicMigrator::up(&db, None)
        .await
        .expect("airdynamic migrator");
    db
}

pub async fn exec(db: &DatabaseConnection, sql: &str, values: Vec<sea_orm::Value>) {
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        sql,
        values,
    ))
    .await
    .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// A workspace `ws` with no promoted revision.
pub async fn workspace(db: &DatabaseConnection, ws: Uuid) {
    exec(
        db,
        "INSERT INTO workspaces (id, name) VALUES ($1, 'airdynamic')",
        vec![ws.into()],
    )
    .await;
}

/// A ready revision of `ws`, not promoted, at a commit of its own (one ready main revision
/// per commit).
pub async fn revision(db: &DatabaseConnection, ws: Uuid) -> Uuid {
    let rev = Uuid::new_v4();
    exec(
        db,
        "INSERT INTO revisions (revision_id, workspace_id, git_sha, branch, schema_version, \
         status, kind, compiler_version, started_at, file_count_seen, file_count_compiled, \
         file_count_failed) \
         VALUES ($1, $2, $3, 'main', 1, 'ready', 'main', 'test', now(), 0, 0, 0)",
        vec![rev.into(), ws.into(), rev.simple().to_string().into()],
    )
    .await;
    rev
}

pub async fn promote(db: &DatabaseConnection, ws: Uuid, rev: Uuid) {
    exec(
        db,
        "UPDATE workspaces SET current_revision_id = $1 WHERE id = $2",
        vec![rev.into(), ws.into()],
    )
    .await;
}

/// A workspace `ws` serving a fresh revision, which is returned.
pub async fn promoted(db: &DatabaseConnection, ws: Uuid) -> Uuid {
    workspace(db, ws).await;
    let rev = revision(db, ws).await;
    promote(db, ws, rev).await;
    rev
}

/// One `airdynamic_definitions` row.
pub struct Definition<'a> {
    pub ws: Uuid,
    pub rev: Uuid,
    pub world: &'a str,
    pub source: &'a str,
    pub schema_hash: String,
}

pub async fn define(db: &DatabaseConnection, d: Definition<'_>) {
    exec(
        db,
        "INSERT INTO airdynamic_definitions (revision_id, world, workspace_id, file_path, \
         source, schema_hash, compiled_at) VALUES ($1, $2, $3, $4, $5, $6, now())",
        vec![
            d.rev.into(),
            d.world.into(),
            d.ws.into(),
            format!("worlds/{}.dynamic.yml", d.world).into(),
            d.source.into(),
            d.schema_hash.into(),
        ],
    )
    .await;
}

/// A build of `world`, served as `environment`, stored under the world's build-store key
/// ([`oxy_api_airdynamic::store_key`]).
pub async fn serve_build(
    db: &DatabaseConnection,
    ws: Uuid,
    world: &str,
    environment: &str,
    schema_hash: [u8; 16],
) -> Uuid {
    let build = Uuid::new_v4();
    exec(
        db,
        "INSERT INTO airdynamic_builds (id, workspace_id, world, store_key, schema_hash) \
         VALUES ($1, $2, $3, $4, $5)",
        vec![
            build.into(),
            ws.into(),
            world.into(),
            oxy_api_airdynamic::store_key(ws, world).to_string().into(),
            hex::encode(schema_hash).into(),
        ],
    )
    .await;
    exec(
        db,
        "INSERT INTO airdynamic_environments (workspace_id, world, environment, build_id) \
         VALUES ($1, $2, $3, $4)",
        vec![ws.into(), world.into(), environment.into(), build.into()],
    )
    .await;
    build
}

/// The ledger's backend, read and stalled directly.
pub struct PgProbe(pub DatabaseConnection);

#[derive(FromQueryResult)]
struct SummaryRow {
    check_code: String,
    target: String,
    producer: String,
    count: i64,
}

#[derive(FromQueryResult)]
struct StampRow {
    last_written_at: Option<i64>,
}

fn check_code(name: &str) -> CheckCode {
    (0..=u8::MAX)
        .filter_map(|b| CheckCode::try_from(b).ok())
        .find(|c| c.as_str() == name)
        .unwrap_or_else(|| panic!("unknown check code {name}"))
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

fn summary_of(rows: Vec<SummaryRow>) -> CheckSummary {
    let mut keyed: Vec<_> = rows
        .into_iter()
        .map(|r| {
            let target = non_empty(r.target).map(|t| TargetId::from(t.as_str()));
            let producer = non_empty(r.producer).map(Arc::<str>::from);
            (check_code(&r.check_code), target, producer, r.count)
        })
        .collect();
    keyed.sort_by(|a, b| (a.0 as u8, &a.1, &a.2).cmp(&(b.0 as u8, &b.1, &b.2)));
    let mut s = CheckSummary::default();
    for (check, target, producer, count) in keyed {
        s.check.push(check);
        s.target.push(target);
        s.producer.push(producer);
        s.count
            .push(u64::try_from(count).expect("a non-negative count"));
    }
    s
}

#[async_trait::async_trait]
impl LedgerProbe for PgProbe {
    async fn stall(&self, ws: Uuid) {
        exec(
            &self.0,
            "UPDATE airdynamic_watermarks SET lease_until = now() - interval '1 second' \
             WHERE workspace_id = $1 AND run_id IS NOT NULL",
            vec![ws.into()],
        )
        .await;
    }

    async fn check_rows(&self, run: &RunRef) -> CheckSummary {
        let rows = SummaryRow::find_by_statement(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT check_code, target, producer, count FROM airdynamic_check_summaries \
             WHERE workspace_id = $1 AND world = $2 AND world_kind = $3 AND run_id = $4",
            [
                run.workspace_id.into(),
                run.world.to_string().into(),
                run.stamp.world_kind.as_str().into(),
                run.run_id.to_string().into(),
            ],
        ))
        .all(&self.0)
        .await
        .expect("read check summaries");
        summary_of(rows)
    }

    async fn last_written_at(&self, job: &ScoreJob) -> Option<i64> {
        StampRow::find_by_statement(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT last_written_at FROM airdynamic_watermarks \
             WHERE workspace_id = $1 AND world = $2 AND world_kind = $3",
            [
                job.workspace_id.into(),
                job.world.to_string().into(),
                job.world_kind.as_str().into(),
            ],
        ))
        .one(&self.0)
        .await
        .expect("read the stamp")
        .and_then(|r| r.last_written_at)
    }
}
