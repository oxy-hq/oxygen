//! [`HttpPredictionRecorder`]: the one writer (design §11.1) as the HTTP producer reaches it.
//! It loads the world compiled at the workspace's promoted revision, then records through the
//! engine's `record_predictions` / `record_decisions` with `source: Http`, as a real world,
//! under the target `{ app_id: nil, environment: "http" }`.
//!
//! Which world, read in two steps:
//! - no promoted revision is `RunError::NotCompiled`, which the routes answer 503 with
//!   `Retry-After` (the workspace compiles, then the call works);
//! - a promoted revision with a row for the world this binary cannot use (it no longer
//!   parses, or its `schema_hash` drifted) is `NotCompiled` too (plan S4): a recompile fixes it;
//! - a promoted revision with no row for the world is [`UNKNOWN_WORLD`]
//!   (`PortError::Refused`), 404 at the routes. A promotion that drops a world takes its
//!   routes away the same way (plan Review Focus 5).

use crate::PostgresDefinitionStore;
use oxy_airdynamic::ports::control::{CompiledWorld, DefinitionStore};
use oxy_airdynamic::ports::{
    PortError, PredictionRecorder, RecordOutcome, RecordPorts, RecordTarget,
};
use oxy_airdynamic::prediction::{RecordCall, record_decisions, record_predictions};
use oxy_airdynamic::rows::{DecisionRows, ProducerRows};
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic_wire::codes::{PredictionSource, WorldKind};
use sea_orm::DatabaseConnection;
use std::sync::Arc;
use uuid::Uuid;

/// What a world the promoted revision does not hold refuses with.
pub const UNKNOWN_WORLD: &str = "unknown world";

/// The revision label a `NotCompiled` carries when the workspace has promoted none.
const NO_REVISION: &str = "(none promoted)";

/// The HTTP producer's writer.
pub struct HttpPredictionRecorder {
    db: DatabaseConnection,
    ports: RecordPorts,
}

/// The environment every HTTP call records under.
const HTTP_ENVIRONMENT: &str = "http";

/// The target a producer without an app records under: no app, `environment` its own.
pub(crate) fn target(workspace_id: Uuid, world: &str, environment: &str) -> RecordTarget {
    RecordTarget {
        workspace_id,
        world: world.to_string(),
        app_id: Uuid::nil(),
        environment: environment.into(),
    }
}

/// The target every HTTP call records under: no app, environment `http`.
fn http_target(workspace_id: Uuid, world: &str) -> RecordTarget {
    target(workspace_id, world, HTTP_ENVIRONMENT)
}

impl HttpPredictionRecorder {
    pub fn new(db: DatabaseConnection, ports: RecordPorts) -> Self {
        Self { db, ports }
    }

    /// The world compiled at `workspace_id`'s promoted revision.
    pub async fn world(&self, workspace_id: Uuid, world: &str) -> Result<CompiledWorld, RunError> {
        let revision = oxy_compile::served_revision::promoted_revision(&self.db, workspace_id)
            .await
            .map_err(|e| PortError::Unavailable(format!("read the promoted revision: {e}")))?
            .ok_or_else(|| RunError::NotCompiled {
                revision: Arc::from(NO_REVISION),
            })?;
        let store = PostgresDefinitionStore::new(self.db.clone());
        let rev = revision.to_string();
        if let Some(compiled) = store.load(workspace_id, &rev, world).await? {
            return Ok(compiled);
        }
        match store.has_row(workspace_id, revision, world).await? {
            // The row no longer parses, or its hash drifted: a recompile fixes it (S4).
            true => Err(RunError::NotCompiled {
                revision: Arc::from(rev),
            }),
            false => Err(PortError::Refused(UNKNOWN_WORLD.to_string()).into()),
        }
    }

    /// Records a producer's rows into `world` (design §11.1).
    pub async fn predictions(
        &self,
        workspace_id: Uuid,
        world: &str,
        rows: ProducerRows,
    ) -> Result<RecordOutcome, RunError> {
        let compiled = self.world(workspace_id, world).await?;
        let at = http_target(workspace_id, world);
        record_predictions(&self.ports, &call(&at, &compiled), rows).await
    }

    /// Records the HTTP producer's decisions into `world`: each row's `target` must be one the
    /// world declares, compared exactly, before its series key counts.
    pub async fn http_decisions(
        &self,
        workspace_id: Uuid,
        world: &str,
        d: HttpDecisions,
    ) -> Result<RecordOutcome, RunError> {
        let compiled = self.world(workspace_id, world).await?;
        named_targets_declared(&compiled, &d.target)?;
        targets_declared(&compiled, &d.rows)?;
        let at = http_target(workspace_id, world);
        record_decisions(&self.ports, &call(&at, &compiled), d.rows).await
    }

    /// Records decisions into `world`, their series keys already built (the driver port's
    /// callers). The key's target is checked by prefix only: use [`Self::http_decisions`]
    /// where the target names are at hand.
    pub async fn decisions(
        &self,
        workspace_id: Uuid,
        world: &str,
        rows: DecisionRows,
    ) -> Result<RecordOutcome, RunError> {
        let compiled = self.world(workspace_id, world).await?;
        targets_declared(&compiled, &rows)?;
        let at = http_target(workspace_id, world);
        record_decisions(&self.ports, &call(&at, &compiled), rows).await
    }
}

/// Decisions as the HTTP body names them: each row's `target`, beside the rows whose series
/// keys were built from it.
#[derive(Debug, Clone)]
pub struct HttpDecisions {
    pub target: Vec<String>,
    pub rows: DecisionRows,
}

fn undeclared_target(world: &CompiledWorld, what: &str) -> RunError {
    PortError::Refused(format!(
        "decision {what} names no target declared in world `{}`",
        world.def.name
    ))
    .into()
}

/// Every name in `targets` is exactly a target the world declares.
fn named_targets_declared(world: &CompiledWorld, targets: &[String]) -> Result<(), RunError> {
    let declared = |t: &String| world.def.targets.iter().any(|d| d.name == *t);
    match targets.iter().find(|t| !declared(t)) {
        Some(t) => Err(undeclared_target(world, &format!("target `{t}`"))),
        None => Ok(()),
    }
}

/// Every decision's series is `world|target|entity` for a target the world declares. The
/// engine checks only the world prefix and the action, so an undeclared target is refused
/// here, before any I/O.
fn targets_declared(world: &CompiledWorld, rows: &DecisionRows) -> Result<(), RunError> {
    let prefixes: Vec<String> = (world.def.targets.iter())
        .map(|t| format!("{}|{}|", world.def.name, t.name))
        .collect();
    let undeclared = (rows.series.iter()).find(|s| !prefixes.iter().any(|p| s.0.starts_with(p)));
    match undeclared {
        Some(s) => Err(undeclared_target(world, &format!("series `{}`", s.0))),
        None => Ok(()),
    }
}

/// A real world's record call from `source`.
pub(crate) fn call_from<'a>(
    at: &'a RecordTarget,
    world: &'a CompiledWorld,
    source: PredictionSource,
) -> RecordCall<'a> {
    RecordCall {
        at,
        world,
        world_kind: WorldKind::Real,
        source,
    }
}

fn call<'a>(at: &'a RecordTarget, world: &'a CompiledWorld) -> RecordCall<'a> {
    call_from(at, world, PredictionSource::Http)
}

/// The port's error for a record call's: a port's own error as it is, not compiled as
/// unavailable (it clears once the workspace compiles), a refused input as refused.
fn port_error(e: RunError) -> PortError {
    match e {
        RunError::Port(p) => p,
        RunError::NotCompiled { .. } | RunError::Busy { .. } | RunError::LeaseLost => {
            PortError::Unavailable(e.to_string())
        }
        other => PortError::Refused(other.to_string()),
    }
}

/// The driver port over the same calls. The target's workspace and world are the call's;
/// its app and environment are always the HTTP producer's (`nil`, `http`).
#[async_trait::async_trait]
impl PredictionRecorder for HttpPredictionRecorder {
    async fn record(
        &self,
        at: RecordTarget,
        rows: ProducerRows,
    ) -> Result<RecordOutcome, PortError> {
        self.predictions(at.workspace_id, &at.world, rows)
            .await
            .map_err(port_error)
    }

    async fn record_decisions(
        &self,
        at: RecordTarget,
        rows: DecisionRows,
    ) -> Result<RecordOutcome, PortError> {
        self.decisions(at.workspace_id, &at.world, rows)
            .await
            .map_err(port_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_compiled_is_unavailable_and_a_kernel_refusal_refused() {
        let nc = RunError::NotCompiled {
            revision: Arc::from("r"),
        };
        assert!(matches!(port_error(nc), PortError::Unavailable(_)));
        let k = RunError::Kernel(oxy_airdynamic::error::KernelError::Param("p"));
        assert!(matches!(port_error(k), PortError::Refused(_)));
        let unknown = RunError::Port(PortError::Refused(UNKNOWN_WORLD.into()));
        assert!(matches!(port_error(unknown), PortError::Refused(m) if m == UNKNOWN_WORLD));
    }

    #[test]
    fn the_target_is_the_http_producer() {
        let t = http_target(Uuid::from_u128(1), "w");
        assert_eq!(
            (t.app_id, t.environment.as_str(), t.world.as_str()),
            (Uuid::nil(), "http", "w")
        );
    }
}
