//! The production [`WorldModuleRunner`]: a world's module build (`world.js`, design §9.2) run
//! in V8, reached through the app-core seam [`WorldModuleHost`] (this surface may not name
//! the crate where V8 lives; the composition root hands the host in).
//!
//! Each export call opens the build on an isolate of its own, calls it once in world mode
//! (`frames` are the wire both ways) on a blocking thread under the [`ModuleLimits`] time
//! limit (`watchdog`), and drops it. The one exception is [`HostModuleRunner::observe_twice`],
//! the replay gate's determinism check: two `observe` calls on one session, so state kept in
//! module scope shows. What can be refused without V8 is refused first: no host,
//! a build with no store key, a param that is not a scalar, a step outside `i32`.
//!
//! Accepted limits of the wire: a null `f64` goes in as `NaN`, and an answer may hold no
//! `NaN`, so a `derive` that passes a null through is refused; an `I64` column with a null or
//! a value past `i32` goes as `f64` and comes back from `derive` as `F64`; `cx.seed` is its
//! low 53 bits, exact as a JS number. Fields keep their `view.member` names (world mode
//! accepts a dotted field).
//!
//! Errors (D10): what the module did (a throw, a wrong shape, the time or heap limit, a bad
//! answer) is `Refused`, so a score run fails without a retry and with the export named (a
//! throw that names a row of the input names its position and step too, never its entity
//! key); a host fault (no isolate, no artifact) is `Unavailable`, retried. An error names
//! the export, the class (threw, wrong shape, did not load, a limit) and the row's position
//! and step, never text the module wrote: a gate report stores it in Oxy's Postgres, and a
//! module can write an org value into its message. That text, cut to [`MAX_MODULE_TEXT`]
//! characters, goes to a `tracing::warn!` line under the build only.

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
use oxy_surface_core::decision_seam::{
    DecisionCallError, DecisionHostError, DecisionModuleSession,
};
use serde_json::{Value, json};
use uuid::Uuid;

use frames::Frame;

/// The variable naming the isolate's heap ceiling, in MiB (read by `BootConfig`).
pub const HEAP_MB_VAR: &str = "OXY_AIRDYNAMIC_MODULE_HEAP_MB";
/// The variable naming one export call's time limit, in seconds (read by `BootConfig`).
pub const SECS_VAR: &str = "OXY_AIRDYNAMIC_MODULE_SECS";

/// The most characters of a module's own error text the warn line keeps.
pub const MAX_MODULE_TEXT: usize = 500;

/// `why` cut to [`MAX_MODULE_TEXT`] characters (never inside one), `…` marking a cut.
pub(crate) fn capped(why: String) -> String {
    match why.char_indices().nth(MAX_MODULE_TEXT) {
        Some((end, _)) => format!("{}…", &why[..end]),
        None => why,
    }
}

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

    /// Whether this node runs world modules at all (it has a V8 host).
    pub fn has_host(&self) -> bool {
        self.host.is_some()
    }

    fn host(&self) -> Result<&Arc<dyn WorldModuleHost>, PortError> {
        self.host.as_ref().ok_or_else(|| {
            PortError::Refused(
                "module worlds run from plan 5: publish a build with `oxyc airdynamic publish`"
                    .into(),
            )
        })
    }

    /// Opens the build for one call of `export` with `frames`: the session and the batch.
    async fn open_call(
        &self,
        export: &'static str,
        c: &ModuleCall<'_>,
        frames: &[(&str, &StageRows)],
    ) -> Result<(Box<dyn DecisionModuleSession>, (String, Vec<u8>)), PortError> {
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
        let opened = host
            .open(open)
            .await
            .map_err(|e| open_error(export, e, c))?;
        Ok((opened.session, batch))
    }

    /// Calls `export` with `frames` (the first, then `cx`, then the rest). `None` when the
    /// module does not export it.
    async fn call(
        &self,
        export: &'static str,
        c: &ModuleCall<'_>,
        frames: &[(&str, &StageRows)],
    ) -> Result<Option<Frame>, PortError> {
        let (session, batch) = self.open_call(export, c, frames).await?;
        let answer = watchdog::call_within(session, export, batch, self.limit()).await?;
        self.answered(export, answer, frames, c)
    }

    fn limit(&self) -> Duration {
        Duration::from_secs(self.limits.call_secs)
    }

    /// An export's answer as a frame; `None` when the module does not export it.
    fn answered(
        &self,
        export: &'static str,
        answer: watchdog::Answer,
        frames: &[(&str, &StageRows)],
        c: &ModuleCall<'_>,
    ) -> Result<Option<Frame>, PortError> {
        match answer {
            Ok((header, data)) => frames::read_answer(export, &header, &data).map(Some),
            Err(DecisionCallError::Shape { why, .. }) if why.starts_with("missing export") => {
                Ok(None)
            }
            Err(e) => Err(self.call_error(export, e, frames.first().map(|f| f.1), c)),
        }
    }

    /// `observe`, called twice with the same `cx` on one session, so state the module keeps
    /// in module scope carries from the first call to the second: the replay gate's
    /// determinism check. Each call runs under the time limit; a first call that fails is the
    /// answer, and the second is not made.
    pub async fn observe_twice(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        aux: Option<&StageRows>,
    ) -> Result<(ObservedRows, ObservedRows), PortError> {
        let frames = observe_frames(rows, aux);
        let (session, batch) = self.open_call("observe", c, &frames).await?;
        let (first, session) =
            watchdog::call_keeping(session, "observe", batch.clone(), self.limit()).await?;
        let a = match (self.answered("observe", first, &frames, c)).and_then(|f| observed(f, c)) {
            Ok(a) => a,
            Err(e) => {
                watchdog::drop_on_thread(session);
                return Err(e);
            }
        };
        let second = watchdog::call_within(session, "observe", batch, self.limit()).await?;
        let b = observed(self.answered("observe", second, &frames, c)?, c)?;
        Ok((a, b))
    }

    /// What the module did wrong, as the run reports it: the class, and for a throw that
    /// names a row of the call's first frame (`rows`) that row's position and step. The
    /// module's own text goes to [`logged`] only (module doc).
    fn call_error(
        &self,
        export: &str,
        e: DecisionCallError,
        rows: Option<&StageRows>,
        c: &ModuleCall<'_>,
    ) -> PortError {
        let ModuleLimits { heap_mb, call_secs } = self.limits;
        let why = match e {
            DecisionCallError::Thrown {
                row: Some(r), why, ..
            } => {
                logged(export, c, "threw", why);
                format!("threw at row {r}{}", row_named(rows, r))
            }
            DecisionCallError::Thrown { why, .. } => {
                logged(export, c, "threw", why);
                "threw".to_owned()
            }
            DecisionCallError::Shape { why, .. } => {
                logged(export, c, "returned the wrong shape", why);
                "returned the wrong shape".to_owned()
            }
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

/// ` (step T)` for row `r` of `rows`, or nothing when it is not one. Never the entity key:
/// the text may be stored (module doc).
fn row_named(rows: Option<&StageRows>, r: usize) -> String {
    let found = rows.and_then(|rows| rows.t.get(r));
    found.map_or_else(String::new, |t| format!(" (step {t})"))
}

/// `observe`'s frames: `rows`, then `aux` when the stage declares any.
fn observe_frames<'a>(
    rows: &'a StageRows,
    aux: Option<&'a StageRows>,
) -> Vec<(&'static str, &'a StageRows)> {
    let mut frames = vec![("rows", rows)];
    frames.extend(aux.map(|a| ("aux", a)));
    frames
}

/// `observe`'s answer, which the module must export.
fn observed(f: Option<Frame>, c: &ModuleCall<'_>) -> Result<ObservedRows, PortError> {
    match f {
        Some(f) => frames::decode_observed(&f, c.def),
        None => Err(PortError::Refused("module exports no observe".into())),
    }
}

/// The module's own text for `export`'s failure (`class`), [`capped`], to the log under the
/// build: never into an error, which a gate report stores in Oxy's Postgres (module doc).
fn logged(export: &str, c: &ModuleCall<'_>, class: &str, why: String) {
    tracing::warn!(
        build = %c.build.id,
        world = %c.def.name,
        stage = %c.cx.stage,
        export,
        module_text = %capped(why),
        "airdynamic module {class}"
    );
}

/// A module's fault refuses; the host's is retried.
fn open_error(export: &str, e: DecisionHostError, c: &ModuleCall<'_>) -> PortError {
    match e {
        DecisionHostError::ModuleLoad(why) => {
            logged(export, c, "did not load", why);
            PortError::Refused(format!("{export}: the world module did not load"))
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
pub(crate) fn check_params(params: &WorldParams) -> Result<(), PortError> {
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
        let frames = observe_frames(rows, aux);
        observed(self.call("observe", c, &frames).await?, c)
    }

    async fn events(&self, c: &ModuleCall<'_>, rows: &StageRows) -> Result<EventBatch, PortError> {
        match self.call("events", c, &[("rows", rows)]).await? {
            Some(f) => frames::decode_events(&f, c.def),
            None => Ok(EventBatch::default()),
        }
    }

    /// Not yet: world mode cannot carry a `PredictionFrame`, so a world whose producer reads
    /// the warehouse cannot run its module's `ingest`.
    async fn ingest(
        &self,
        _: &ModuleCall<'_>,
        _: &str,
        _: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        self.host()?;
        Err(PortError::Refused(
            "module ingest is not supported yet: worlds with warehouse producers can't run a module".into(),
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
    fn module_text_is_capped_on_a_char_boundary() {
        assert_eq!(capped("short".into()), "short");
        let exact = "é".repeat(MAX_MODULE_TEXT);
        assert_eq!(capped(exact.clone()), exact);
        let long = "é".repeat(MAX_MODULE_TEXT + 7);
        let cut = capped(long);
        assert_eq!(cut.chars().count(), MAX_MODULE_TEXT + 1);
        assert!(cut.ends_with("é…"), "{cut}");
    }

    #[test]
    fn a_thrown_row_names_its_step_not_its_entity() {
        let rows = StageRows {
            entity: vec![Arc::from("entity-key-7781")],
            t: vec![102],
            ..StageRows::default()
        };
        assert_eq!(row_named(Some(&rows), 0), " (step 102)");
        assert_eq!(row_named(Some(&rows), 1), "");
        assert_eq!(row_named(None, 0), "");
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
