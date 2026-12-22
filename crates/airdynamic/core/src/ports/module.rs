//! The world's TypeScript module (design §9.2), as the engine calls it.

use super::PortError;
use super::control::ModuleBuild;
use super::semantic::StageRows;
use crate::batch::{EventBatch, TargetId};
use crate::rows::ProducerRows;
use oxy_airdynamic_wire::codes::CensorKind;
use oxy_airdynamic_wire::hash::{Encoder, h64, splitmix64};
use oxy_airdynamic_wire::world::WorldDef;
use std::sync::Arc;

/// A world's `params`, as a module call's `cx.params`.
pub type WorldParams = Arc<serde_json::Map<String, serde_json::Value>>;

/// The `cx` a module export receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldContext {
    /// The world's `params` (D6). Only numbers, strings and booleans may reach a module: a
    /// value that is anything else (`null`, a list, a map, a YAML `.inf`) is passed as is,
    /// and the module runner refuses it.
    pub params: WorldParams,
    pub stage: Arc<str>,
    /// Seeds any randomness in the module, so a rerun is reproducible.
    pub seed: u64,
    /// In grain steps: a row after it is not settled yet.
    pub settled_through: i64,
}

/// The seed of a module call for `stage` of `world` over a window ending at step `to`:
/// `splitmix64(h64(world ‖ stage ‖ i64(to)))`, so a rerun of the same window reproduces it.
pub fn module_seed(world: &str, stage: &str, to: i64) -> u64 {
    let mut e = Encoder::new();
    e.str(world);
    e.str(stage);
    e.i64(to);
    splitmix64(h64(&e.finish()))
}

/// `def.params` as JSON, once per run. A value JSON cannot hold (a non-finite number, a map
/// with a non-string key) becomes `null`, which the module runner refuses by name.
pub fn world_params(def: &WorldDef) -> WorldParams {
    let params = def
        .params
        .iter()
        .map(|(k, v)| {
            let v = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
            (k.clone(), v)
        })
        .collect();
    Arc::new(params)
}

/// One call into the module: the world, the build that runs, and the context.
#[derive(Debug, Clone)]
pub struct ModuleCall<'a> {
    pub def: &'a WorldDef,
    pub build: &'a ModuleBuild,
    pub cx: WorldContext,
}

/// `observe`'s output: one interval per (entity, target, t). Bounds may be `±∞` in memory;
/// the store writes an infinite bound as `NULL` beside its `kind`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObservedRows {
    pub entity: Vec<Arc<str>>,
    pub target: Vec<TargetId>,
    pub t: Vec<i64>,
    pub lo: Vec<f64>,
    pub hi: Vec<f64>,
    pub kind: Vec<CensorKind>,
}

/// Runs the world's module build.
///
/// An export the module does not define is the adapter's to answer, never an error: `derive`
/// returns its input, `events` returns an empty batch, and `ingest` returns
/// `PortError::Refused`. `observe` is required. `on_alarm` is added in phase 1b.
///
/// What `derive` returns is the customer's code and untrusted: it must keep the
/// [`StageRows`] shape (every column as long as `t`, rows strictly sorted by (entity, t), no
/// repeated key). L1 checks it with [`StageRows::check_shape`] and fails the run otherwise.
#[async_trait::async_trait]
pub trait WorldModuleRunner: Send + Sync {
    async fn derive(&self, c: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError>;
    /// `aux` is the stage's `auxiliary` measures over the same range, when it declares any.
    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        aux: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError>;
    async fn events(&self, c: &ModuleCall<'_>, rows: &StageRows) -> Result<EventBatch, PortError>;
    /// A warehouse producer's rows, mapped to [`ProducerRows`] (design §11.1).
    async fn ingest(
        &self,
        c: &ModuleCall<'_>,
        producer: &str,
        rows: &StageRows,
    ) -> Result<ProducerRows, PortError>;
}
