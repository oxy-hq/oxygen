//! Which decision runs the workspace's experiments name: the run each design's
//! `outcome.decision` froze its candidate and prediction from (*Test it live*). Decision
//! retention keeps those runs' detail, since the experiment's report links back to the
//! run; `oxy-server` answers the decision surface's `DecisionExperiments` port with this.

use std::collections::HashSet;

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use uuid::Uuid;

/// Every decision run id a design in `workspace_id` names, drafts and frozen designs
/// alike. A value that is not a UUID names no run and is skipped.
pub async fn frozen_decision_runs(
    db: &DatabaseConnection,
    workspace_id: Uuid,
) -> Result<HashSet<Uuid>, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT DISTINCT d.config -> 'outcome' -> 'decision' ->> 'run_id' AS run_id \
             FROM experiment_designs d JOIN experiments e ON e.id = d.experiment_id \
             WHERE e.workspace_id = $1 \
               AND d.config -> 'outcome' -> 'decision' ->> 'run_id' IS NOT NULL",
            [workspace_id.into()],
        ))
        .await?;
    let mut runs = HashSet::new();
    for row in rows {
        let id: String = row.try_get("", "run_id")?;
        if let Ok(id) = Uuid::parse_str(id.trim()) {
            runs.insert(id);
        }
    }
    Ok(runs)
}
