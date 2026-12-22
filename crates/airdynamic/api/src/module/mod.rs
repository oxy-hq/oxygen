//! The production [`WorldModuleRunner`]: a world's module build (`world.js`, design §9.2) run
//! in V8, reached through the app-core seam [`WorldModuleHost`] (this surface may not name
//! the crate where V8 lives; the composition root hands the host in).
//!
//! Each export call opens the build on an isolate of its own, calls it once in world mode
//! (`frames` are the wire both ways) on a blocking thread under the [`ModuleLimits`] time
//! limit (`watchdog`), and drops it. What can be refused without V8 is refused first: no host,
//! a build with no store key, a param that is not a scalar, a step outside `i32`.
//!
//! Accepted limits of the wire: a null `f64` goes in as `NaN`, and an answer may hold no
//! `NaN`, so a `derive` that passes a null through is refused; an `I64` column with a null or
//! a value past `i32` goes as `f64` and comes back from `derive` as `F64`; `cx.seed` is its
//! low 53 bits, exact as a JS number. Fields keep their `view.member` names (world mode
//! accepts a dotted field).
//!
//! Errors (D10): what the module did (a throw, a wrong shape, the time or heap limit, a bad
//! answer) is `Refused`, so a score run fails without a retry and with the export named; a
//! host fault (no isolate, no artifact) is `Unavailable`, retried.

pub mod frames;
mod watchdog;

use std::sync::Arc;
use std::time::Duration;

use oxy_airdynamic::batch::EventBatch;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::module::{ModuleCall, ObservedRows, WorldModuleRunner, WorldParams};
use oxy_airdynamic::ports::semantic::StageRows;
use oxy_airdynamic::rows::ProducerRows;
use oxy_decision_wire::wire::BatchBuilder;
use oxy_surface_core::airdynamic_seam::{OpenWorldModule, WorldModuleHost};
use oxy_surface_core::config::BootConfig;
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionHostError};
use serde_json::{Value, json};
use uuid::Uuid;

use frames::Frame;

/// The variable naming the isolate's heap ceiling, in MiB (read by `BootConfig`).
pub const HEAP_MB_VAR: &str = "OXY_AIRDYNAMIC_MODULE_HEAP_MB";
/// The variable naming one export call's time limit, in seconds (read by `BootConfig`).
pub const SECS_VAR: &str = "OXY_AIRDYNAMIC_MODULE_SECS";

/// The limits every module call runs under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleLimits {
    pub heap_mb: u32,
    pub call_secs: u64,
}

impl ModuleLimits {
    /// This process's `BootConfig` (`airdynamic_module`): [`HEAP_MB_VAR`] (default 512) and
    /// [`SECS_VAR`] (default 300).
    pub fn from_boot() -> Self {
        let c = BootConfig::current().airdynamic_module;
        Self {
            heap_mb: c.heap_mb,
            call_secs: c.call_secs,
        }
    }
}

/// The build-store namespace of a world's builds (D7): `v5(workspace_id, "airdynamic:" ‖
/// world)`. Publish stores under it; the run reads it back from `airdynamic_builds.store_key`.
pub fn store_key(workspace_id: Uuid, world: &str) -> Uuid {
    Uuid::new_v5(&workspace_id, format!("airdynamic:{world}").as_bytes())
}

/// Runs a world's module build in V8 (see the module doc).
#[derive(Clone)]
pub struct HostModuleRunner {
    host: Option<Arc<dyn WorldModuleHost>>,
    limits: ModuleLimits,
}

impl HostModuleRunner {
    /// Over `host`, under [`ModuleLimits::from_boot`]. `None` (a node with no V8) refuses every
    /// call.
    pub fn new(host: Option<Arc<dyn WorldModuleHost>>) -> Self {
        Self::with_limits(host, ModuleLimits::from_boot())
    }

    pub fn with_limits(host: Option<Arc<dyn WorldModuleHost>>, limits: ModuleLimits) -> Self {
        Self { host, limits }
    }

    fn host(&self) -> Result<&Arc<dyn WorldModuleHost>, PortError> {
        self.host.as_ref().ok_or_else(|| {
            PortError::Refused(
                "module worlds run from plan 5: publish a build with `oxyc airdynamic publish`"
                    .into(),
            )
        })
    }

    /// Calls `export` with `frames` (the first, then `cx`, then the rest). `None` when the
    /// module does not export it.
    async fn call(
        &self,
        export: &'static str,
        c: &ModuleCall<'_>,
        frames: &[(&str, &StageRows)],
    ) -> Result<Option<Frame>, PortError> {
        let host = self.host()?;
        let store_key = (c.build.store_key)
            .ok_or_else(|| PortError::Refused("build has no store key".into()))?;
        check_params(&c.cx.params)?;
        let batch = world_batch(c, frames)?;
        let open = OpenWorldModule {
            store_key,
            build_id: c.build.id.to_string(),
            seed: c.cx.seed,
            heap_mb: self.limits.heap_mb,
        };
        let opened = host.open(open).await.map_err(|e| open_error(export, e))?;
        let limit = Duration::from_secs(self.limits.call_secs);
        match watchdog::call_within(opened.session, export, batch, limit).await? {
            Ok((header, data)) => frames::read_answer(export, &header, &data).map(Some),
            Err(DecisionCallError::Shape { why, .. }) if why.starts_with("missing export") => {
                Ok(None)
            }
            Err(e) => Err(self.call_error(export, e)),
        }
    }

    fn call_error(&self, export: &str, e: DecisionCallError) -> PortError {
        let ModuleLimits { heap_mb, call_secs } = self.limits;
        let why = match e {
            DecisionCallError::Thrown {
                row: Some(r), why, ..
            } => format!("threw at row {r}: {why}"),
            DecisionCallError::Thrown { why, .. } => format!("threw: {why}"),
            DecisionCallError::Shape { why, .. } => why,
            DecisionCallError::Terminated => {
                format!("stopped at the {call_secs} s time limit ({SECS_VAR})")
            }
            DecisionCallError::HeapLimit => {
                format!("reached the {heap_mb} MiB heap limit ({HEAP_MB_VAR})")
            }
            DecisionCallError::Gone => format!(
                "the module's isolate ended (the {call_secs} s time limit or the {heap_mb} MiB heap limit)"
            ),
        };
        PortError::Refused(format!("{export}: {why}"))
    }
}

/// A module's fault refuses; the host's is retried.
fn open_error(export: &str, e: DecisionHostError) -> PortError {
    match e {
        DecisionHostError::ModuleLoad(why) => {
            PortError::Refused(format!("{export}: the world module did not load: {why}"))
        }
        e @ (DecisionHostError::ArtifactMissing(_) | DecisionHostError::Spawn(_)) => {
            PortError::Unavailable(format!("{export}: {e}"))
        }
    }
}

/// The largest integer magnitude a JS number holds exactly: 2^53.
const JS_EXACT_INT: u64 = 1 << 53;

/// D6: a module's `cx.params` holds finite numbers, strings and booleans only, and an
/// integer no larger than JS holds exactly (a non-finite float reaches the map as `null`).
fn check_params(params: &WorldParams) -> Result<(), PortError> {
    for (name, v) in params.iter() {
        if !(v.is_number() || v.is_string() || v.is_boolean()) {
            return Err(PortError::Refused(format!(
                "param {name} must be a finite number, string or boolean"
            )));
        }
        let magnitude = v.as_u64().or_else(|| v.as_i64().map(i64::unsigned_abs));
        if magnitude.is_some_and(|m| m > JS_EXACT_INT) {
            return Err(PortError::Refused(format!(
                "param {name} is beyond what javascript holds exactly"
            )));
        }
    }
    Ok(())
}

/// `cx.seed` as the module sees it: the low 53 bits, so the JSON number is exact in JS.
const JS_SAFE_SEED: u64 = (1 << 53) - 1;

/// The batch of a world call: each of `frames` a column group, and the header's `world` (the
/// `cx` and the arguments in order: the first frame, `cx`, the rest).
fn world_batch(
    c: &ModuleCall<'_>,
    frames: &[(&str, &StageRows)],
) -> Result<(String, Vec<u8>), PortError> {
    let rows = frames.first().map_or(0, |(_, r)| r.t.len());
    let mut b = BatchBuilder::new(0.0, rows);
    for (group, stage) in frames {
        frames::encode_stage(stage, group, &mut b)?;
    }
    let (header, data) = b.finish();
    let mut args: Vec<Value> = frames.iter().map(|(g, _)| json!({ "frame": g })).collect();
    args.insert(args.len().min(1), json!({ "cx": true }));
    let mut header: Value = serde_json::from_str(&header)
        .map_err(|e| PortError::Unavailable(format!("the batch header: {e}")))?;
    header["world"] = json!({
        "cx": {
            "params": &*c.cx.params,
            "seed": c.cx.seed & JS_SAFE_SEED,
            "stage": &*c.cx.stage,
            "settledThrough": c.cx.settled_through,
        },
        "args": args,
    });
    Ok((header.to_string(), data))
}

#[async_trait::async_trait]
impl WorldModuleRunner for HostModuleRunner {
    async fn derive(&self, c: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError> {
        match self.call("derive", c, &[("rows", &rows)]).await? {
            Some(f) => frames::decode_stage(&f),
            None => Ok(rows),
        }
    }

    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        aux: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        let mut frames = vec![("rows", rows)];
        frames.extend(aux.map(|a| ("aux", a)));
        match self.call("observe", c, &frames).await? {
            Some(f) => frames::decode_observed(&f, c.def),
            None => Err(PortError::Refused("module exports no observe".into())),
        }
    }

    async fn events(&self, c: &ModuleCall<'_>, rows: &StageRows) -> Result<EventBatch, PortError> {
        match self.call("events", c, &[("rows", rows)]).await? {
            Some(f) => frames::decode_events(&f, c.def),
            None => Ok(EventBatch::default()),
        }
    }

    /// Deferred to phase 1b: world mode cannot carry a `PredictionFrame` yet.
    async fn ingest(
        &self,
        _: &ModuleCall<'_>,
        _: &str,
        _: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        self.host()?;
        Err(PortError::Refused(
            "module ingest arrives with warehouse producers (phase 1b)".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: Vec<(&str, Value)>) -> WorldParams {
        Arc::new(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    fn refusal(pairs: Vec<(&str, Value)>) -> String {
        match check_params(&params(pairs)) {
            Err(PortError::Refused(why)) => why,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn an_integer_param_past_two_to_the_53_is_refused() {
        let exact = 1i64 << 53;
        assert!(check_params(&params(vec![("n", json!(exact)), ("m", json!(-exact))])).is_ok());
        assert_eq!(
            refusal(vec![("n", json!(exact + 1))]),
            "param n is beyond what javascript holds exactly"
        );
        assert_eq!(
            refusal(vec![("n", json!(-exact - 1))]),
            "param n is beyond what javascript holds exactly"
        );
        assert_eq!(
            refusal(vec![("n", json!(u64::MAX))]),
            "param n is beyond what javascript holds exactly"
        );
        assert!(check_params(&params(vec![("f", json!(1e300)), ("s", json!("x"))])).is_ok());
    }

    #[test]
    fn a_non_finite_param_is_refused_as_non_finite() {
        // serde_json holds no NaN or infinity: one becomes `null` in the params map.
        let why = refusal(vec![("h", json!(f64::NAN))]);
        assert_eq!(why, "param h must be a finite number, string or boolean");
        let why = refusal(vec![("h", json!(f64::INFINITY))]);
        assert!(why.contains("finite"), "{why}");
        let why = refusal(vec![("h", json!([1]))]);
        assert!(why.contains("finite number, string or boolean"), "{why}");
    }
}
