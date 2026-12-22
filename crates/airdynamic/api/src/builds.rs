//! The build store (design §9.3; plan 5, D5–D7): a module world's published builds, in
//! `airdynamic_builds`, and which build each environment serves, in `airdynamic_environments`.
//! The module's JavaScript goes in the custom-app build store, through `DecisionApps`, under
//! the world's own namespace ([`store_key`]) and the build row's id.
//!
//! - [`publish`] records a build, stores its module, points `staging` at it (`served_at`
//!   null) and queues the replay gate in the transaction that moves the pointer.
//! - [`record_gate`] writes the gate's verdict on the build. A pass stamps staging's
//!   `served_at` only while staging still points at that build, in the same statement.
//! - [`promote`] points `production` at a build the gate passed, staging's or a named one,
//!   so an older passed build can be promoted after staging moved on, while its world file is
//!   still the compiled one (a rollback across a world change would fail every score run).
//!
//! Who may call these (the org's app-publish authority) is the routes' to check.

use crate::control::PostgresDefinitionStore;
use crate::gate_task::{GatePayload, enqueue_gate};
use crate::module::{check_params, store_key};
use agentic_core::run_queue::RunQueue;
use agentic_core::task_queue::Enqueued;
use oxy_airdynamic::gate::GateReport;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::DefinitionStore;
use oxy_airdynamic::ports::module::world_params;
use oxy_airdynamic_wire::world::{ObserveMode, WorldDef, parse_world, schema_hash};
use oxy_surface_core::airdynamic_seam::WORLD_MODULE_PATH;
use oxy_surface_core::decision_ports::DecisionApps;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, FromQueryResult,
    Statement, TransactionTrait, Value,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The largest module a build may hold.
pub const MAX_MODULE_BYTES: usize = 8 * 1024 * 1024;

/// How many builds [`list`] answers, newest first.
pub const LIST_LIMIT: u64 = 50;

/// A publish: the world file the module was built against, and the bundled module.
#[derive(Debug, Clone, Deserialize)]
pub struct PublishBuild {
    /// The `.dynamic.yml` text. The world is the one it names.
    pub world_file: String,
    /// The bundled module (JavaScript, ES module), stored as [`WORLD_MODULE_PATH`].
    pub module: String,
    /// The commit it was built from, when known.
    #[serde(default)]
    pub commit_sha: Option<String>,
}

/// What a publish answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Published {
    pub build: Uuid,
    /// The world file's `schema_hash`, hex.
    pub schema_hash: String,
    /// Whether it equals the definition compiled at the promoted revision. `false` is not a
    /// refusal, but the build's gate fails it and promote refuses it, for good: push the world
    /// file, wait for its compile, then publish again.
    pub matches_compiled: bool,
}

/// Who publishes, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Publisher {
    pub workspace_id: Uuid,
    pub user_id: Uuid,
}

/// One build, as [`list`] answers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BuildRow {
    pub build: Uuid,
    pub schema_hash: String,
    pub commit_sha: Option<String>,
    pub created_by: Option<Uuid>,
    /// RFC 3339.
    pub created_at: String,
    /// The gate's verdict; `None` until it ran.
    pub gate: Option<GateReport>,
    /// The environments pointing at it, by name.
    pub environments: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("{0}")]
    Invalid(String),
    #[error("this world declares `observe: exact`: it has no module to publish")]
    NoModule,
    #[error("the build has not passed the replay gate")]
    NotServed,
    #[error(
        "this build was made for another version of the world file than the workspace has \
         compiled: publish a build of the current world file"
    )]
    BuildMismatch,
    #[error("no such build")]
    NotFound,
    #[error("the module is larger than {MAX_MODULE_BYTES} bytes")]
    TooLarge,
    #[error("build store: {0}")]
    Store(String),
    #[error(transparent)]
    Db(#[from] DbErr),
}

fn stmt(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

/// The world `req` publishes, once everything that can be refused without a write is checked.
fn checked_world(req: &PublishBuild) -> Result<WorldDef, BuildError> {
    if req.module.len() > MAX_MODULE_BYTES {
        return Err(BuildError::TooLarge);
    }
    if req.module.trim().is_empty() {
        return Err(BuildError::Invalid("`module` is empty".into()));
    }
    let def = parse_world(&req.world_file)
        .map_err(|e| BuildError::Invalid(format!("world_file: {e}")))?;
    if def.observe == Some(ObserveMode::Exact) || def.module.is_none() {
        return Err(BuildError::NoModule);
    }
    // D6: the rule the module runner applies to `cx.params`, applied at publish.
    check_params(&world_params(&def)).map_err(|e| match e {
        PortError::Refused(why) | PortError::Unavailable(why) => BuildError::Invalid(why),
        other => BuildError::Invalid(other.to_string()),
    })?;
    Ok(def)
}

/// Publishes `req`'s module as a new build of the world its file names, points `staging` at
/// it and queues its gate (see the module doc).
///
/// The row is written before the module. When the module cannot be stored, or the staging
/// pointer and gate cannot be committed, the row and any stored module are deleted again
/// ([`release_build`], as a decision publish does), so a failed publish leaves no build, no
/// pointer and no gate behind. Once that commit lands the publish has happened:
/// `matches_compiled` is advisory, so a failure to read it is logged and answers `false`.
pub async fn publish(
    db: &DatabaseConnection,
    apps: &dyn DecisionApps,
    queue: &dyn RunQueue<DatabaseTransaction>,
    who: &Publisher,
    req: PublishBuild,
) -> Result<Published, BuildError> {
    let def = checked_world(&req)?;
    let world = def.name.clone();
    let hash = schema_hash(&def);
    let build = Uuid::now_v7();
    let key = store_key(who.workspace_id, &world);
    let row = NewBuild {
        who,
        world: &world,
        build,
        hash: &hash,
        req: &req,
    };
    insert_build(db, &row).await?;
    let files = vec![(WORLD_MODULE_PATH.to_string(), req.module.into_bytes())];
    if let Err(e) = apps.put_build(key, &build.to_string(), files).await {
        release_build(db, None, key, build).await;
        return Err(BuildError::Store(e));
    }
    let gate = GatePayload {
        workspace_id: who.workspace_id,
        world,
        build,
    };
    if let Err(e) = stage(db, queue, &gate).await {
        // The transaction rolled back: nothing points at the build and no gate is queued.
        release_build(db, Some(apps), key, build).await;
        return Err(e);
    }
    let matches_compiled = matches_compiled(db, who.workspace_id, &gate.world, hash)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, %build, "airdynamic: publish could not read the compiled world");
            false
        });
    Ok(Published {
        build,
        schema_hash: hex::encode(hash),
        matches_compiled,
    })
}

/// Deletes a publish's build row that nothing points at and no gate is queued for, and its
/// stored module when `apps` is given (the module was stored). Best effort: a failure is
/// logged, as the publish's own error is the answer.
async fn release_build(
    db: &DatabaseConnection,
    apps: Option<&dyn DecisionApps>,
    key: Uuid,
    build: Uuid,
) {
    if let Some(apps) = apps
        && let Err(e) = apps.delete_build(key, &build.to_string()).await
    {
        tracing::warn!(error = %e, %build, "airdynamic: deleting an unpublished build's module");
    }
    let gone = stmt(
        "DELETE FROM airdynamic_builds WHERE id = $1",
        vec![build.into()],
    );
    if let Err(e) = db.execute_raw(gone).await {
        tracing::warn!(error = %e, %build, "airdynamic: releasing an unpublished build");
    }
}

/// The `airdynamic_builds` row a publish writes.
struct NewBuild<'a> {
    who: &'a Publisher,
    world: &'a str,
    build: Uuid,
    hash: &'a [u8; 16],
    req: &'a PublishBuild,
}

/// The build row. `artifact` records what was stored and from which commit; the storage key
/// is not kept, as it follows from [`store_key`] and the build id.
async fn insert_build(db: &DatabaseConnection, b: &NewBuild<'_>) -> Result<(), DbErr> {
    let NewBuild {
        who,
        world,
        build,
        hash,
        req,
    } = *b;
    let artifact = serde_json::json!({
        "path": WORLD_MODULE_PATH,
        "bytes": req.module.len(),
        "commit_sha": req.commit_sha,
    });
    db.execute_raw(stmt(
        "INSERT INTO airdynamic_builds \
             (id, workspace_id, world, store_key, schema_hash, artifact, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        vec![
            build.into(),
            who.workspace_id.into(),
            world.into(),
            store_key(who.workspace_id, world).to_string().into(),
            hex::encode(hash).into(),
            artifact.into(),
            who.user_id.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Points `staging` at the build with `served_at` cleared and queues its gate, in one
/// transaction.
async fn stage(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<DatabaseTransaction>,
    gate: &GatePayload,
) -> Result<(), BuildError> {
    let txn = db.begin().await?;
    txn.execute_raw(stmt(
        "INSERT INTO airdynamic_environments (workspace_id, world, environment, build_id, served_at) \
         VALUES ($1, $2, 'staging', $3, NULL) \
         ON CONFLICT (workspace_id, world, environment) DO UPDATE \
             SET build_id = EXCLUDED.build_id, served_at = NULL",
        vec![
            gate.workspace_id.into(),
            gate.world.as_str().into(),
            gate.build.into(),
        ],
    ))
    .await?;
    // A join (the build's gate is already live) removed this call's run row through `txn`,
    // so the pointer commits either way.
    let queued = enqueue_gate(&txn, queue, gate)
        .await
        .map_err(|e| BuildError::Store(format!("queue the gate: {e}")))?;
    if let Enqueued::Joined { task_id, .. } = queued {
        tracing::info!(build = %gate.build, %task_id, "airdynamic gate already queued for this build");
    }
    txn.commit().await?;
    Ok(())
}

/// Whether `hash` is the schema hash of `world` as compiled, for this binary, at the
/// workspace's promoted revision. No revision or no definition is `false`.
async fn matches_compiled(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    world: &str,
    hash: [u8; 16],
) -> Result<bool, DbErr> {
    let Some(revision) = oxy_compile::served_revision::promoted_revision(db, workspace_id).await?
    else {
        return Ok(false);
    };
    let defs = PostgresDefinitionStore::new(db.clone());
    let compiled = defs
        .load(workspace_id, &revision.to_string(), world)
        .await
        .map_err(|e| DbErr::Custom(e.to_string()))?;
    Ok(compiled.is_some_and(|c| c.schema_hash == hash))
}

/// `at` (UTC microseconds) as a `timestamptz`, exactly.
const AT_AS_TIMESTAMP: &str =
    "to_timestamp(0) + (b.gate->>'at')::bigint * interval '1 microsecond'";

#[derive(Debug, FromQueryResult)]
struct TargetRow {
    id: Uuid,
}

#[derive(Debug, FromQueryResult)]
struct HashRow {
    schema_hash: String,
}

/// Whether `build`'s world file is the one compiled at the promoted revision ([`matches_compiled`],
/// as publish and the gate judge it). A stored hash that will not parse matches nothing.
async fn build_matches(
    db: &DatabaseConnection,
    ws: Uuid,
    world: &str,
    build: Uuid,
) -> Result<bool, DbErr> {
    let row = HashRow::find_by_statement(stmt(
        "SELECT schema_hash FROM airdynamic_builds WHERE id = $1",
        vec![build.into()],
    ))
    .one(db)
    .await?;
    let hash: Option<[u8; 16]> = row
        .and_then(|r| hex::decode(r.schema_hash).ok())
        .and_then(|b| b.try_into().ok());
    match hash {
        Some(hash) => matches_compiled(db, ws, world, hash).await,
        None => Ok(false),
    }
}

/// The build a promote names: `build` when given (it must be this world's), else staging's.
async fn promote_target(
    db: &DatabaseConnection,
    ws: Uuid,
    world: &str,
    build: Option<Uuid>,
) -> Result<Uuid, BuildError> {
    let row = match build {
        Some(id) => TargetRow::find_by_statement(stmt(
            "SELECT id FROM airdynamic_builds WHERE id = $1 AND workspace_id = $2 AND world = $3",
            vec![id.into(), ws.into(), world.into()],
        ))
        .one(db)
        .await?,
        None => {
            TargetRow::find_by_statement(stmt(
                "SELECT build_id AS id FROM airdynamic_environments \
                 WHERE workspace_id = $1 AND world = $2 AND environment = 'staging'",
                vec![ws.into(), world.into()],
            ))
            .one(db)
            .await?
        }
    };
    row.map(|r| r.id).ok_or(BuildError::NotFound)
}

/// Points `production` of `world` at `build` (staging's when `None`), which the gate must have
/// passed and whose world file must still be the compiled one ([`BuildError::BuildMismatch`]
/// otherwise); its `served_at` is the gate's `at`. Answers the build promoted.
///
/// The gate check and the write are one statement, so a verdict that changes between the read
/// of the target and the write cannot slip a failed build through.
pub async fn promote(
    db: &DatabaseConnection,
    ws: Uuid,
    world: &str,
    build: Option<Uuid>,
) -> Result<Uuid, BuildError> {
    let target = promote_target(db, ws, world, build).await?;
    if !build_matches(db, ws, world, target).await? {
        return Err(BuildError::BuildMismatch);
    }
    let sql = format!(
        "INSERT INTO airdynamic_environments (workspace_id, world, environment, build_id, served_at) \
         SELECT b.workspace_id, b.world, 'production', b.id, {AT_AS_TIMESTAMP} \
         FROM airdynamic_builds b \
         WHERE b.id = $1 AND jsonb_typeof(b.gate->'passed') = 'boolean' \
           AND (b.gate->>'passed')::boolean \
           AND jsonb_typeof(b.gate->'at') = 'number' \
         ON CONFLICT (workspace_id, world, environment) DO UPDATE \
             SET build_id = EXCLUDED.build_id, served_at = EXCLUDED.served_at \
         RETURNING build_id AS id"
    );
    let moved = TargetRow::find_by_statement(stmt(&sql, vec![target.into()]))
        .one(db)
        .await?;
    moved.map(|r| r.id).ok_or(BuildError::NotServed)
}

#[derive(Debug, FromQueryResult)]
struct GateRow {
    gate: Option<serde_json::Value>,
}

/// The gate verdict of the build a promote of `build` names (see [`promote`]): `None` when
/// the gate has not run, its report is unreadable, or there is no such build. What a refused
/// promote shows its caller.
pub async fn gate_of(
    db: &DatabaseConnection,
    ws: Uuid,
    world: &str,
    build: Option<Uuid>,
) -> Result<Option<GateReport>, DbErr> {
    let target = match promote_target(db, ws, world, build).await {
        Ok(id) => id,
        Err(BuildError::Db(e)) => return Err(e),
        Err(_) => return Ok(None),
    };
    let row = GateRow::find_by_statement(stmt(
        "SELECT gate FROM airdynamic_builds WHERE id = $1",
        vec![target.into()],
    ))
    .one(db)
    .await?;
    Ok(row
        .and_then(|r| r.gate)
        .and_then(|g| serde_json::from_value(g).ok()))
}

#[derive(Debug, FromQueryResult)]
struct OrgRow {
    org_id: Option<Uuid>,
}

/// The org workspace `ws` belongs to: whose app-publish authority a publish or promote needs.
/// `None` for an unknown workspace or one in no org.
pub async fn org_of(db: &DatabaseConnection, ws: Uuid) -> Result<Option<Uuid>, DbErr> {
    let row = OrgRow::find_by_statement(stmt(
        "SELECT org_id FROM workspaces WHERE id = $1",
        vec![ws.into()],
    ))
    .one(db)
    .await?;
    Ok(row.and_then(|r| r.org_id))
}

/// The world `req.world_file` names, when it parses; [`publish`] reports a file that does not.
pub fn world_named(req: &PublishBuild) -> Option<String> {
    parse_world(&req.world_file).ok().map(|def| def.name)
}

/// Writes `report` as `build`'s gate. A pass stamps staging's `served_at` from `report.at`,
/// only while staging still points at `build`: a late pass of an older build leaves a newer
/// staging unstamped. One transaction, and the stamp is one conditional statement.
pub async fn record_gate(
    db: &DatabaseConnection,
    build: Uuid,
    report: &GateReport,
) -> Result<(), DbErr> {
    let gate = serde_json::to_value(report).map_err(|e| DbErr::Custom(e.to_string()))?;
    let txn = db.begin().await?;
    txn.execute_raw(stmt(
        "UPDATE airdynamic_builds SET gate = $2 WHERE id = $1",
        vec![build.into(), gate.into()],
    ))
    .await?;
    if report.passed {
        txn.execute_raw(stmt(
            "UPDATE airdynamic_environments \
             SET served_at = to_timestamp(0) + $2::bigint * interval '1 microsecond' \
             WHERE environment = 'staging' AND build_id = $1",
            vec![build.into(), report.at.into()],
        ))
        .await?;
    }
    txn.commit().await
}

#[derive(Debug, FromQueryResult)]
struct ListRow {
    id: Uuid,
    schema_hash: String,
    artifact: Option<serde_json::Value>,
    created_by: Option<Uuid>,
    created_at: chrono::DateTime<chrono::FixedOffset>,
    gate: Option<serde_json::Value>,
    environments: Option<String>,
}

impl From<ListRow> for BuildRow {
    fn from(r: ListRow) -> Self {
        let commit_sha = r
            .artifact
            .as_ref()
            .and_then(|a| a.get("commit_sha"))
            .and_then(|c| c.as_str())
            .map(str::to_owned);
        let gate = r.gate.and_then(|g| match serde_json::from_value(g) {
            Ok(report) => Some(report),
            Err(e) => {
                tracing::warn!(build = %r.id, error = %e, "airdynamic build has an unreadable gate report");
                None
            }
        });
        let environments = r
            .environments
            .map(|e| e.split(',').map(str::to_owned).collect())
            .unwrap_or_default();
        Self {
            build: r.id,
            schema_hash: r.schema_hash,
            commit_sha,
            created_by: r.created_by,
            created_at: r.created_at.to_rfc3339(),
            gate,
            environments,
        }
    }
}

/// `world`'s builds, newest first (at most [`LIST_LIMIT`]), each with the environments
/// pointing at it.
pub async fn list(db: &DatabaseConnection, ws: Uuid, world: &str) -> Result<Vec<BuildRow>, DbErr> {
    let rows = ListRow::find_by_statement(stmt(
        "SELECT b.id, b.schema_hash, b.artifact, b.created_by, b.created_at, b.gate, \
             string_agg(e.environment, ',' ORDER BY e.environment) AS environments \
         FROM airdynamic_builds b \
         LEFT JOIN airdynamic_environments e ON e.build_id = b.id \
         WHERE b.workspace_id = $1 AND b.world = $2 \
         GROUP BY b.id \
         ORDER BY b.created_at DESC, b.id DESC \
         LIMIT $3",
        vec![ws.into(), world.into(), (LIST_LIMIT as i64).into()],
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(BuildRow::from).collect())
}
