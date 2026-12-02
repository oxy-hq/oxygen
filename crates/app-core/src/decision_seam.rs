//! The decision engine's seam to the V8 isolate that runs a decision module.
//!
//! A surface may not depend on another, so the decision run in `oxy-api-decision`
//! reaches the isolate (`oxy-api-custom-apps`, where V8 lives) through what is
//! declared here, and only that: the traits and their errors. The wire both
//! sides speak and the backtest window are data, in `oxy-decision-wire`.
//! [`DecisionModuleHost`] opens a module from a decision build, and the
//! [`DecisionModuleSession`] it answers calls the module's exports.
//!
//! The words in these errors reach a run's status and the app author, so they
//! are a contract: they say what the module did, never how the host is built.

use std::sync::Arc;

use uuid::Uuid;

use crate::custom_app_environment::AppEnvironment;

/// One call into a decision module failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum DecisionCallError {
    /// The export threw. `row` is set when it threw a `DecisionRowError`
    /// naming the batch row it was working on.
    #[error("`{export}` threw{}: {why}", at_row(.row))]
    Thrown {
        export: String,
        row: Option<usize>,
        why: String,
    },
    /// The export ran but its answer is not the shape the engine reads: not an
    /// object of column groups, a column of the wrong length, a value that is
    /// not a number, a `NaN`, or no such export.
    #[error("`{export}` returned the wrong shape: {why}")]
    Shape { export: String, why: String },
    /// The module reached the run's heap ceiling and was stopped. The isolate
    /// is gone; every later call answers [`DecisionCallError::Gone`].
    #[error("the decision module reached its heap limit")]
    HeapLimit,
    /// The run stopped the module (cancel or wall time). The isolate is gone.
    #[error("the decision module was stopped")]
    Terminated,
    /// The isolate no longer exists: an earlier call ended it, or its thread
    /// exited.
    #[error("the decision isolate is no longer running")]
    Gone,
}

fn at_row(row: &Option<usize>) -> String {
    row.map(|r| format!(" at row {r}")).unwrap_or_default()
}

/// A decision isolate could not be opened.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum DecisionHostError {
    /// The build has no artifact at the module's path, or is not the build of the file
    /// the run is for.
    #[error("the decision module artifact is missing: {0}")]
    ArtifactMissing(String),
    /// The platform could not start the isolate (thread, runtime, heap
    /// ceiling). Not the module's fault.
    #[error("could not start the decision isolate: {0}")]
    Spawn(String),
    /// The module did not compile, or its top-level statements threw, ran out
    /// of heap or did not finish in time. The module's fault.
    #[error("the decision module did not load: {0}")]
    ModuleLoad(String),
}

/// Which module to open, and under what limits.
///
/// The module is a decision build (`oxyc decision publish`): a decision belongs to no app,
/// so the host reads it from the build store under the decision's own namespace
/// (`store_id`), never from a workspace or an app's bundle. The loaders
/// (`initialState`, `currentParameters`, `sampler`) read through a read-only `ctx` that
/// runs as the workspace: its semantic model and warehouse, and no app's stores.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenDecisionModule {
    pub org_id: Uuid,
    pub project_id: Uuid,
    /// The decision's name, for traces and messages.
    pub decision: String,
    /// The build-store namespace the decision's builds are stored under.
    pub store_id: Uuid,
    /// The build-store key of the build (`decision_builds.build_id`), not its row id.
    pub build_id: String,
    /// The artifact inside the build: [`DECISION_MODULE_PATH`].
    pub module_path: String,
    /// The environment whose build this is.
    pub environment: AppEnvironment,
    /// The run's seed; every call's `Math.random` restarts from it.
    pub seed: u64,
    /// The isolate's heap ceiling, in MiB.
    pub heap_mb: u32,
}

/// The one artifact a decision build holds: the bundled module.
pub const DECISION_MODULE_PATH: &str = "decision.js";

/// An opened module and the sha256 (hex) of the artifact it was loaded from.
pub struct OpenedModule {
    pub session: Box<dyn DecisionModuleSession>,
    pub module_hash: String,
}

/// Opens decision modules. Implemented where V8 lives (`oxy-api-custom-apps`)
/// and handed to `oxy-app` by the composition root.
#[async_trait::async_trait]
pub trait DecisionModuleHost: Send + Sync {
    /// Load `req.module_path` from the build, hash it and start its isolate.
    async fn open(&self, req: OpenDecisionModule) -> Result<OpenedModule, DecisionHostError>;
}

/// One module, loaded on one isolate for the life of a run. Every call
/// blocks: call it from a blocking thread, never from an async task.
pub trait DecisionModuleSession: Send {
    /// Call a batched export (`policy`, `businessLogic`) with one packed
    /// batch: a JSON header naming each column's `[offset, len]` in `f64`
    /// elements over `data`, little-endian `f64`s. Answers the same shape.
    /// The export sees no `ctx`.
    fn call(
        &mut self,
        export: &str,
        header: String,
        data: Vec<u8>,
    ) -> Result<(String, Vec<u8>), DecisionCallError>;

    /// Call a loader (`initialState`, `currentParameters`, `sampler`) as
    /// `export(ctx, ...args)`, `args` a JSON array, `ctx` the read-only one.
    fn call_json(
        &mut self,
        export: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, DecisionCallError>;

    /// Stops the module from any thread (cancel, wall time): the call in
    /// flight answers [`DecisionCallError::Terminated`].
    fn terminator(&self) -> Arc<dyn Fn() + Send + Sync>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_thrown_names_the_row_when_there_is_one() {
        let with_row = DecisionCallError::Thrown {
            export: "policy".into(),
            row: Some(3),
            why: "bad".into(),
        };
        assert_eq!(with_row.to_string(), "`policy` threw at row 3: bad");
        let without = DecisionCallError::Thrown {
            export: "policy".into(),
            row: None,
            why: "bad".into(),
        };
        assert_eq!(without.to_string(), "`policy` threw: bad");
    }
}
