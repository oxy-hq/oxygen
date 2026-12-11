//! What the queue carries for one decision run.
//!
//! The payload points at the compiled definition (`revision_id` + `decision_name`) rather
//! than carrying the spec by value: a revision's rows never change, so re-reading them on a
//! re-claim reads the same spec, and the run row records its `spec_hash` to prove it.

use oxy_decision_wire::listing::Listing;
use oxy_decision_wire::window::DecisionWindow;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

/// `TaskSpec::Custom` discriminator: the persisted task-queue contract.
pub const DECISION_RUN_KIND: &str = "decision_run";

/// `optimize` searches the parameters; `evaluate` simulates the candidates given;
/// `backtest` replays a past window on actual inputs (with candidates, a counterfactual
/// replay paired against the then-live run, ruling R-b6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Optimize,
    Evaluate,
    Backtest,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Optimize => "optimize",
            Self::Evaluate => "evaluate",
            Self::Backtest => "backtest",
        }
    }

    /// Simulates the baseline and the given candidates, no search (`evaluate`'s engine).
    pub fn evaluates(self) -> bool {
        matches!(self, Self::Evaluate | Self::Backtest)
    }
}

/// The budgets a request asks for. Each only lowers the server's and the file's caps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestBudgets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cells: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_seconds: Option<u64>,
}

/// Whose build runs the module, and where its loaders read (ruling R-a1): production
/// unless the run asked for staging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunEnvironment {
    #[default]
    Production,
    Staging,
}

impl RunEnvironment {
    /// The `app_environments.name` whose build pointer the run follows.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Staging => "staging",
        }
    }

    pub fn app_environment(self) -> AppEnvironment {
        match self {
            Self::Production => AppEnvironment::Production,
            Self::Staging => AppEnvironment::Staging,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecisionRunPayload {
    pub run_id: Uuid,
    pub workspace_id: Uuid,
    pub org_id: Uuid,
    pub revision_id: Uuid,
    pub decision_name: String,
    pub mode: Mode,
    /// `evaluate`'s candidates, each `{ <param>: value }`; empty for `optimize`.
    #[serde(default)]
    pub candidates: Vec<Map<String, Value>>,
    #[serde(default)]
    pub budgets: RequestBudgets,
    #[serde(default)]
    pub environment: RunEnvironment,
    /// Keep per-entity per-step detail for the baseline and the top candidates.
    #[serde(default)]
    pub keep_detail: bool,
    /// `backtest`'s past window, validated at start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<DecisionWindow>,
    /// `backtest`'s then-live parameters, `{ <param>: value }`; `None` reads
    /// `currentParameters` as of the window's start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Map<String, Value>>,
    /// `optimize`'s parameters held at their live values (validated at start): the search
    /// gives each one level, so a comparison can search one side's levers with the other
    /// side's at live.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hold: Vec<String>,
    /// The comparison this run is one side of ([`super::comparison`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<ComparisonTag>,
    /// The backtest series this run is one window of ([`super::backtest_series`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesTag>,
    /// The apps whose build in the run's environment listed the decision at start
    /// (`oxy-app.json`'s `decisions`), and the levers each owns: who may poll and read the
    /// run, and whose live values it folds in. `shares` on a run an earlier build queued.
    #[serde(default, alias = "shares", skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<Listing>,
}

/// One window of a backtest series: the series' id and the window's place in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesTag {
    pub id: Uuid,
    pub index: usize,
}

/// One side of a comparison: the comparison's id and the side's name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComparisonTag {
    pub id: Uuid,
    pub side: String,
}
