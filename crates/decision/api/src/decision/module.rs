//! The engine's [`Module`] and [`InputSource`] over a decision module running
//! behind the app-core seam (`oxy_surface_core::decision_seam`).
//!
//! Both borrow one [`SharedSession`]: the step loop calls the module's
//! batched exports through [`IsolateModule`], and a `source: custom` input
//! asks the module's `sampler` through [`SamplerSource`]. Every call blocks,
//! so the engine runs on a blocking thread.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut};
use oxy_decision::{Frame, InputError, InputSource, Module, ModuleError, PolicyBatch, Rng};
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionModuleSession};

use super::codec::{self, Contract};

/// One opened module, shared by the module adapter and the samplers of a run.
pub type SharedSession = RefCell<Box<dyn DecisionModuleSession>>;

/// The export the `source: custom` inputs are sampled from.
pub const SAMPLER: &str = "sampler";

/// A failed call, as the engine reports it: the export, the step, the module's
/// words, and the batch row when the module named one (the engine locates it).
fn module_error(export: &str, t: usize, e: DecisionCallError) -> ModuleError {
    let (why, row) = match e {
        DecisionCallError::Thrown { why, row, .. } => (format!("threw: {why}"), row),
        DecisionCallError::Shape { why, .. } => (why, None),
        other => (other.to_string(), None),
    };
    ModuleError {
        export: export.to_string(),
        t,
        why,
        row,
    }
}

/// [`Module`] over a session: each batch packed into the columnar wire, each
/// answer decoded and checked against the spec's [`Contract`].
pub struct IsolateModule<'s> {
    session: &'s SharedSession,
    contract: Contract,
}

impl<'s> IsolateModule<'s> {
    pub fn new(session: &'s SharedSession, contract: Contract) -> Self {
        Self { session, contract }
    }

    fn call(
        &self,
        export: &str,
        t: usize,
        (header, data): (String, Vec<u8>),
    ) -> Result<(String, Vec<u8>), ModuleError> {
        (self.session.borrow_mut())
            .call(export, header, data)
            .map_err(|e| module_error(export, t, e))
    }
}

impl Module for IsolateModule<'_> {
    fn policy(&mut self, export: &str, batch: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let (header, data) = self.call(export, batch.t, codec::encode_policy_batch(batch))?;
        codec::decode_frame(&header, &data, batch.shape.rows())
            .map_err(|why| module_error_why(export, batch.t, why))
    }

    fn business_logic(
        &mut self,
        export: &str,
        batch: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        let wire = codec::encode_business_logic_batch(batch);
        let (header, data) = self.call(export, batch.t, wire)?;
        codec::decode_business_logic_out(&header, &data, batch.shape.rows(), &self.contract)
            .map_err(|why| module_error_why(export, batch.t, why))
    }
}

fn module_error_why(export: &str, t: usize, why: String) -> ModuleError {
    ModuleError {
        export: export.to_string(),
        t,
        why,
        row: None,
    }
}

/// One `source: custom` input, sampled by the module's `sampler` export.
///
/// **[format]** One call per input, the first time a path is asked for:
/// `sampler(ctx, { input, entities, scenarios, steps, seed })`, answering
/// `scenarios × entities × steps` numbers laid out `[scenario][entity][t]`
/// (a `Float64Array` or an array). Cached for the run, so every candidate and
/// every batch reads the same paths.
pub struct SamplerSource<'s> {
    session: &'s SharedSession,
    input: String,
    entities: Vec<String>,
    /// Each entity's position in `entities`: a path is asked for per entity and scenario.
    index: HashMap<String, usize>,
    scenarios: u32,
    steps: usize,
    seed: u64,
    paths: OnceCell<Result<Vec<f64>, String>>,
}

impl<'s> SamplerSource<'s> {
    /// `(scenarios, steps, seed)`: what the sampler is asked to draw.
    pub fn new(
        session: &'s SharedSession,
        input: &str,
        entities: &[String],
        (scenarios, steps, seed): (u32, usize, u64),
    ) -> Self {
        Self {
            session,
            input: input.to_string(),
            entities: entities.to_vec(),
            index: (entities.iter().cloned()).zip(0..).collect(),
            scenarios,
            steps,
            seed,
            paths: OnceCell::new(),
        }
    }

    fn sample(&self) -> Result<Vec<f64>, String> {
        let args = serde_json::json!([{
            "input": self.input,
            "entities": self.entities,
            "scenarios": self.scenarios,
            "steps": self.steps,
            "seed": self.seed,
        }]);
        let answer = (self.session.borrow_mut())
            .call_json(SAMPLER, args)
            .map_err(|e| e.to_string())?;
        let values = answer
            .as_array()
            .ok_or_else(|| "`sampler` did not answer an array of numbers".to_string())?;
        let want = self.scenarios as usize * self.entities.len() * self.steps;
        if values.len() != want {
            return Err(format!(
                "`sampler` answered {} values; {} scenarios × {} entities × {} steps = {want}",
                values.len(),
                self.scenarios,
                self.entities.len(),
                self.steps
            ));
        }
        (values.iter().enumerate())
            .map(|(i, v)| {
                v.as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("`sampler` value {i} is not a finite number"))
            })
            .collect()
    }
}

impl InputSource for SamplerSource<'_> {
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        _rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        debug_assert_eq!(input, self.input, "a sampler serves one input");
        let err = |why: String| InputError {
            input: input.to_string(),
            entity: entity.to_string(),
            why,
        };
        let paths = self.paths.get_or_init(|| self.sample()).as_ref();
        let paths = paths.map_err(|why| err(why.clone()))?;
        let e = (self.index.get(entity).copied())
            .ok_or_else(|| err("the sampler was not asked for this entity".into()))?;
        if scenario >= self.scenarios || steps != self.steps {
            return Err(err(format!(
                "scenario {scenario} × {steps} steps is outside what the sampler drew"
            )));
        }
        let start = (scenario as usize * self.entities.len() + e) * self.steps;
        Ok(paths[start..start + steps].to_vec())
    }
}
