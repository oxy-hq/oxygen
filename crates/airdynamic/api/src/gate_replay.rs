//! The replay a gate runs (plan 5, Call 65): one build of one world, over the stage's recent
//! history, through the module runner, checked by `oxy_airdynamic::gate`. It reads Postgres
//! (the build row, the promoted revision, the definition) and the semantic model, and writes
//! nothing: [`GatePorts`] holds no store, ledger or effect sink, so it cannot. The task
//! records the report it answers.
//!
//! Per stage, in declaration order: the stage's measures over `[settled_through − GATE_STEPS,
//! to]` (the score run's `to`, so the unsettled tail is in the window), its `auxiliary`
//! measures, `derive`, `observe` twice on one session with the same seed, and `events` when
//! the world declares any. The first module failure ends the replay, so a module that never
//! returns costs one time limit.
//!
//! What fails the gate (recorded): anything the module did, a stage read the semantic model
//! refuses or whose data is malformed ([`DATA_FAULT`]: a NULL key, an unreadable bucket, two
//! rows for one entity and step), a build whose `schema_hash` is not the compiled definition's
//! (or no compiled definition), a world with a warehouse producer (module `ingest` is not
//! supported yet). What retries (no verdict): any other `PortError::Unavailable`, an outage.

use crate::HostModuleRunner;
use crate::gate_task::GatePayload;
use crate::semantic::DATA_FAULT;
use oxy_airdynamic::gate::{GATE_STEPS, GateFailure, GateReport, check_observed, check_same};
use oxy_airdynamic::observation::main_measures;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{Clock, CompiledWorld, DefinitionStore, ModuleBuild};
use oxy_airdynamic::ports::module::{
    ModuleCall, WorldContext, WorldModuleRunner, WorldParams, module_seed, world_params,
};
use oxy_airdynamic::ports::semantic::{RowQuery, SemanticReader, StageRows};
use oxy_airdynamic::run::window;
use oxy_airdynamic_wire::world::{ProducerSource, StageDef, WorldDef};
use sea_orm::{DatabaseConnection, DbBackend, FromQueryResult, Statement};
use std::collections::BTreeSet;
use std::sync::Arc;
use uuid::Uuid;

/// The failure of a build that does not match the world as compiled. The gate runs once per
/// build, so the fix is a new build, not a wait.
pub const SCHEMA_MISMATCH: &str = "schema_hash differs from the compiled definition: \
     push the world file, wait for its compile, then publish again";

/// The failure of a world the gate cannot judge yet.
pub const WAREHOUSE_PRODUCER: &str =
    "worlds with warehouse producers can't be gated yet, so this build cannot be promoted";

/// What a replay reaches. Nothing here writes Airhouse, the ledger or a watermark.
#[derive(Clone)]
pub struct GatePorts {
    pub db: DatabaseConnection,
    pub definitions: Arc<dyn DefinitionStore>,
    pub semantic: Arc<dyn SemanticReader>,
    /// The concrete runner: the replay calls `observe` twice on one session.
    pub module: HostModuleRunner,
    pub clock: Arc<dyn Clock>,
}

/// Why a replay ended with no verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateStop {
    /// Infrastructure was unavailable: the queue retries.
    Retry(String),
    /// No such build of this world in this workspace: nothing to record a verdict on.
    NoBuild,
}

/// A replay step that did not go on.
enum Halt {
    Fail(GateFailure),
    Stop(GateStop),
}

fn fail(export: &str, why: impl Into<String>) -> Halt {
    Halt::Fail(GateFailure::new(export, why))
}

/// A port's error during `export`: an outage retries, anything else fails the gate, malformed
/// data ([`DATA_FAULT`]) included, as a retry reads the same data. The runner's text starts
/// with the export already, so it is not said twice.
fn port(export: &'static str) -> impl FnOnce(PortError) -> Halt {
    move |e| match e {
        PortError::Unavailable(why) if why.starts_with(DATA_FAULT) => fail(export, why),
        PortError::Unavailable(why) => Halt::Stop(GateStop::Retry(format!("{export}: {why}"))),
        PortError::Refused(why) => {
            let why = why.strip_prefix(&format!("{export}: ")).unwrap_or(&why);
            fail(export, why)
        }
        other => fail(export, other.to_string()),
    }
}

fn db_stop(what: &str) -> impl FnOnce(sea_orm::DbErr) -> Halt + '_ {
    move |e| {
        tracing::warn!(error = %e, "airdynamic gate: {what}");
        Halt::Stop(GateStop::Retry(format!("{what}: database unavailable")))
    }
}

/// Replays `g.build` and answers its verdict (module doc).
pub async fn replay(p: &GatePorts, g: &GatePayload) -> Result<GateReport, GateStop> {
    let at = p.clock.now_us();
    let mut r = Replay {
        p,
        steps: [0, 0],
        rows: 0,
        failures: Vec::new(),
    };
    match r.run(g, at).await {
        Ok(()) => {}
        Err(Halt::Fail(f)) => r.failures.push(f),
        Err(Halt::Stop(s)) => return Err(s),
    }
    Ok(GateReport::of(at, r.steps, r.rows, r.failures))
}

struct Replay<'a> {
    p: &'a GatePorts,
    steps: [i64; 2],
    rows: usize,
    failures: Vec<GateFailure>,
}

/// What every stage of one replay shares.
struct Subject<'a> {
    workspace_id: Uuid,
    world: &'a CompiledWorld,
    build: &'a ModuleBuild,
    params: WorldParams,
    settled_through: i64,
}

impl Replay<'_> {
    async fn run(&mut self, g: &GatePayload, at: i64) -> Result<(), Halt> {
        // A node with no V8 cannot judge a build: no verdict, and the queue retries it
        // (production nodes all run modules; this guards a misbuilt one).
        if !self.p.module.has_host() {
            return Err(Halt::Stop(GateStop::Retry(
                "this node runs no world modules".into(),
            )));
        }
        let build = load_build(&self.p.db, g)
            .await?
            .ok_or(Halt::Stop(GateStop::NoBuild))?;
        let world = match self.compiled(g).await? {
            Some(w) if w.schema_hash == build.schema_hash => w,
            _ => return Err(fail("world", SCHEMA_MISMATCH)),
        };
        let w = window(&world.def, None, None, at).map_err(|e| fail("world", e.to_string()))?;
        self.steps = [w.settled_through.saturating_sub(GATE_STEPS), w.to];
        if let Some(producer) = warehouse_producer(&world.def) {
            return Err(fail(
                "ingest",
                format!("producer `{producer}` reads the warehouse: {WAREHOUSE_PRODUCER}"),
            ));
        }
        let s = Subject {
            workspace_id: g.workspace_id,
            world: &world,
            build: &build,
            params: world_params(&world.def),
            settled_through: w.settled_through,
        };
        for stage in &world.def.stages {
            self.stage(&s, stage).await?;
            if !self.failures.is_empty() {
                break;
            }
        }
        Ok(())
    }

    /// The world compiled at the promoted revision; `None` when there is none.
    async fn compiled(&self, g: &GatePayload) -> Result<Option<CompiledWorld>, Halt> {
        let revision = oxy_compile::served_revision::promoted_revision(&self.p.db, g.workspace_id)
            .await
            .map_err(db_stop("read the promoted revision"))?;
        let Some(revision) = revision else {
            return Ok(None);
        };
        (self.p.definitions)
            .load(g.workspace_id, &revision.to_string(), &g.world)
            .await
            .map_err(port("world"))
    }

    async fn stage(&mut self, s: &Subject<'_>, stage: &StageDef) -> Result<(), Halt> {
        let def = &s.world.def;
        let main = self.read(s, stage, main_measures(def, stage)).await?;
        self.rows += main.t.len();
        let aux = match stage.auxiliary.is_empty() {
            true => None,
            false => Some(
                self.read(s, stage, stage.auxiliary.iter().cloned().collect())
                    .await?,
            ),
        };
        let call = module_call(s, stage, self.steps[1]);
        let module = &self.p.module;
        let rows = module.derive(&call, main).await.map_err(port("derive"))?;
        rows.check_shape()
            .map_err(|e| fail("derive", format!("answered rows of the wrong shape: {e}")))?;
        self.observe(s, stage, &call, (&rows, aux.as_ref())).await?;
        if !def.events.is_empty() {
            let events = module.events(&call, &rows).await.map_err(port("events"))?;
            events
                .check_shape()
                .map_err(|e| fail("events", format!("answered events of the wrong shape: {e}")))?;
        }
        Ok(())
    }

    /// `observe` twice on one session, its answer checked, then the two compared.
    async fn observe(
        &mut self,
        s: &Subject<'_>,
        stage: &StageDef,
        call: &ModuleCall<'_>,
        (rows, aux): (&StageRows, Option<&StageRows>),
    ) -> Result<(), Halt> {
        let (a, b) = (self.p.module)
            .observe_twice(call, rows, aux)
            .await
            .map_err(port("observe"))?;
        let targets = stage_targets(&s.world.def, stage);
        let observed = check_observed(rows, &a, &targets, s.settled_through);
        match observed.is_empty() {
            true => self.failures.extend(check_same(&a, &b)),
            false => self.failures.extend(observed),
        }
        Ok(())
    }

    /// `measures` at the stage's grain over the replay window; no read for none.
    async fn read(
        &self,
        s: &Subject<'_>,
        stage: &StageDef,
        measures: BTreeSet<String>,
    ) -> Result<StageRows, Halt> {
        if measures.is_empty() {
            return Ok(StageRows::default());
        }
        let q = RowQuery {
            workspace_id: s.workspace_id,
            revision: s.world.revision.clone(),
            grain: stage.grain.clone(),
            measures: measures.into_iter().collect(),
            from: self.steps[0],
            to: self.steps[1],
        };
        let rows = self.p.semantic.rows(&q).await.map_err(port("stage"))?;
        rows.check_shape()
            .map_err(|e| fail("stage", format!("the stage read is malformed: {e}")))?;
        Ok(rows)
    }
}

/// One module call of `stage`, seeded as a score run over a window ending at `to` is.
fn module_call<'a>(s: &Subject<'a>, stage: &StageDef, to: i64) -> ModuleCall<'a> {
    let def = &s.world.def;
    ModuleCall {
        def,
        build: s.build,
        cx: WorldContext {
            params: s.params.clone(),
            stage: Arc::from(stage.name.as_str()),
            seed: module_seed(&def.name, &stage.name, to),
            settled_through: s.settled_through,
        },
    }
}

/// `def` holding only `stage`'s targets: the ones `observe` answers for it.
fn stage_targets(def: &WorldDef, stage: &StageDef) -> WorldDef {
    WorldDef {
        targets: (def.targets.iter())
            .filter(|t| t.stage == stage.name)
            .cloned()
            .collect(),
        ..def.clone()
    }
}

fn warehouse_producer(def: &WorldDef) -> Option<&str> {
    (def.producers.iter())
        .find(|p| p.source == ProducerSource::Warehouse)
        .map(|p| p.name.as_str())
}

#[derive(Debug, FromQueryResult)]
struct BuildRow {
    schema_hash: String,
    store_key: String,
}

/// The payload's build, this workspace's and this world's only. A stored hash that will not
/// parse is no definition's, so it fails as a mismatch; a store key that will not parse is
/// none, which the runner refuses by name.
async fn load_build(db: &DatabaseConnection, g: &GatePayload) -> Result<Option<ModuleBuild>, Halt> {
    let row = BuildRow::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT schema_hash, store_key FROM airdynamic_builds \
         WHERE id = $1 AND workspace_id = $2 AND world = $3",
        [
            g.build.into(),
            g.workspace_id.into(),
            g.world.as_str().into(),
        ],
    ))
    .one(db)
    .await
    .map_err(db_stop("read the build"))?;
    let Some(row) = row else { return Ok(None) };
    let schema_hash: [u8; 16] = hex::decode(&row.schema_hash)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| fail("world", SCHEMA_MISMATCH))?;
    Ok(Some(ModuleBuild {
        id: Arc::from(g.build.to_string()),
        schema_hash,
        store_key: Uuid::parse_str(&row.store_key).ok(),
    }))
}
