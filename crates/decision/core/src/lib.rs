//! Simulate a policy over seeded scenarios and search its parameters.
//!
//! Pure: no database, no HTTP, no async.

pub use oxy_decision_wire::{expr, file, spec};

pub mod airdynamic_record;
pub mod business_logic;
pub mod causal;
pub mod compare;
pub mod delay;
pub mod detail;
pub mod entities;
pub mod frame;
pub mod goal;
pub mod hooks;
pub mod inputs;
pub mod metrics;
pub mod module;
pub mod observed;
pub mod rows;
pub mod run;
pub mod search;
pub mod seed;
pub mod step;

#[cfg(test)]
mod alloc_count;
#[cfg(test)]
mod file_tests;

pub use causal::CoefficientRange;
pub use compare::{EdgeEnds, EdgeSensitivity, MetricDiff, ParameterSensitivity};
pub use detail::{DetailRow, summarize_detail};
pub use frame::Frame;
pub use goal::{Score, Violation};
pub use hooks::{BatchKey, BatchTotals, LevelKey, LevelTotals, NoHooks, RunHooks, Stop};
pub use inputs::{FixedPaths, InputError, InputSource, ScenarioPaths};
pub use metrics::MetricSummary;
pub use module::{Forecast, History, InitialState, Module, ModuleError, PolicyBatch};
pub use oxy_simulation::Rng;
pub use run::{
    Budgets, CODED_BUSINESS_LOGIC, CandidateResult, EvaluateResult, OptimizeResult, Override,
    Partial, PerEntityChoice, PerEntityResult, RunInput, entity_live_problem, evaluate, optimize,
    override_problem, replay, scenarios_drawn,
};
pub use search::Candidate;
pub use spec::{DecisionSpec, EdgeSource, SpecError, parse};
pub use step::Detail;

/// Everything a run can refuse or fail with.
#[derive(Debug, thiserror::Error)]
pub enum DecisionError {
    #[error(transparent)]
    Spec(#[from] spec::SpecError),
    #[error(transparent)]
    BusinessLogic(#[from] business_logic::BusinessLogicError),
    #[error(transparent)]
    Input(#[from] inputs::InputError),
    #[error("causal edge `{0}` is fitted or measured but no coefficient was supplied")]
    UnresolvedEdge(String),
    /// The caller's row sink failed to take a step's rows or to total a `measure:` metric.
    #[error("measure metrics: {0}")]
    Measures(String),
    #[error(transparent)]
    Module(#[from] module::ModuleError),
    /// A module export failed on one row (it named the row), located.
    #[error(
        "module export `{export}` failed for entity `{entity}`, scenario {scenario}, \
         candidate {candidate}, step {t}: {why}"
    )]
    ModuleAt {
        export: String,
        entity: String,
        scenario: u32,
        candidate: usize,
        t: usize,
        why: String,
    },
    #[error(
        "`{field}` is not a finite number for entity `{entity}`, scenario {scenario}, \
         candidate {candidate}, step {t}"
    )]
    NonFinite {
        field: String,
        entity: String,
        scenario: u32,
        candidate: usize,
        t: usize,
    },
    #[error(
        "int state `{field}` is {value}, not a whole number, for entity `{entity}`, \
         scenario {scenario}, candidate {candidate}, step {t}"
    )]
    NotIntegral {
        field: String,
        entity: String,
        scenario: u32,
        candidate: usize,
        t: usize,
        value: f64,
    },
    /// A delay-line schedule refused on one row: `by` is the declared statement or the
    /// coded export.
    #[error(
        "`{by}` could not schedule on delay line `{line}` for entity `{entity}`, \
         scenario {scenario}, candidate {candidate}, step {t}: {why}"
    )]
    Schedule {
        by: String,
        line: String,
        entity: String,
        scenario: u32,
        candidate: usize,
        t: usize,
        why: String,
    },
    #[error("override for entity `{entity}`, parameter `{parameter}`: no such entity or parameter")]
    UnknownOverride { entity: String, parameter: String },
    /// Live values (`RunInput.current`) outside their parameter's resolved bounds.
    #[error("live parameter values outside their bounds: {}", join(.0))]
    LiveOutOfBounds(Vec<LiveOutOfBounds>),
    #[error("no entities to simulate: the entity filter matched nothing")]
    NoEntities,
    #[error(
        "run refused: {entities} entities × {scenarios} scenarios × {steps} steps × \
         {candidates} candidates = {cells} cells, over the budget of {max_cells}"
    )]
    OverBudget {
        entities: u64,
        scenarios: u64,
        steps: u64,
        candidates: u64,
        cells: u64,
        max_cells: u64,
    },
    /// A summary statistic overflowed: the totals are finite but their `what` is not.
    /// `what` is `"mean"`, `"quantile"` or `"paired difference"`.
    #[error("the {what} of metric `{metric}` is not a finite number for candidate {candidate}")]
    NonFiniteSummary {
        metric: String,
        candidate: usize,
        what: &'static str,
    },
    /// The run's hooks said stop, before step `t` of the batch in flight.
    #[error("run cancelled before step {t}")]
    Cancelled { t: usize },
    /// The run's hooks could not save a finished batch.
    #[error("could not save a finished batch: {0}")]
    Hook(String),
}

/// One live value outside its parameter's `[min, max]`.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveOutOfBounds {
    pub parameter: String,
    pub value: f64,
    pub min: f64,
    pub max: f64,
}

impl std::fmt::Display for LiveOutOfBounds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            parameter,
            value,
            min,
            max,
        } = self;
        write!(f, "`{parameter}` = {value} is outside [{min}, {max}]")
    }
}

fn join(v: &[LiveOutOfBounds]) -> String {
    v.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}
