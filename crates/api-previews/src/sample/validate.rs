//! Submit-time validation of a sample (P4 step 2): the branch's pipeline is
//! read from the staging revision, the workspace's facts gathered (a
//! registered sandbox, a managed Airhouse destination), and the rules applied
//! by Airway (`AirwayRuns::plan_sample`: the resources counted offline, nothing
//! called). The answer is stored with the run as [`SampleOptions`].

use agentic_core::preview_sample::rotates_on_use;
use agentic_runtime::airway::preview::{
    PlanSampleError, PlanSampleRequest, PlannedSample, RequestedWindow, SampleWindow,
};
use agentic_runtime::drivers::AirwayRuns;
use oxy_config::airway_spec::AirwayPipelineSpec;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::runs::RunRequestError;

/// What a queued sample runs, as stored in `workspace_preview_runs.options`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleOptions {
    /// The pipeline's own name (its YAML `name:`), which production's rows
    /// are keyed by and its sandbox source is registered under.
    pub pipeline_name: String,
    /// The live dataset the destination writes; its preview schema is where
    /// the sample lands. `None` for an inline (memory) destination.
    pub dataset_name: Option<String>,
    pub window: Option<SampleWindow>,
    #[serde(default)]
    pub resources: Vec<String>,
    /// No window bounds it: the wall-clock cap does.
    pub wall_clock_capped: bool,
}

impl SampleOptions {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    pub fn from_json(options: &Value) -> Result<Self, String> {
        serde_json::from_value(options.clone()).map_err(|e| format!("sample options: {e}"))
    }
}

/// What a sample request asks for: which pipeline, which window, which
/// resources.
pub struct Requested<'a> {
    pub target_ref: &'a str,
    pub window: Option<RequestedWindow>,
    pub resources: &'a [String],
}

/// Validate a sample in the staging revision `revision_id` (module doc).
pub async fn validate(
    db: &DatabaseConnection,
    airway: &dyn AirwayRuns,
    workspace_id: Uuid,
    revision_id: Uuid,
    requested: &Requested<'_>,
) -> Result<SampleOptions, RunRequestError> {
    let target_ref = requested.target_ref;
    let (definition, spec) = staged_pipeline(db, revision_id, target_ref).await?;
    let has_sandbox =
        rotates_on_use(&spec.source.kind) && has_sandbox(db, workspace_id, &spec.name).await?;
    let managed = match spec.destination.database_ref() {
        Some(database) => is_managed_airhouse(db, revision_id, database).await?,
        None => true,
    };
    let planned = airway
        .plan_sample(PlanSampleRequest {
            workspace_id,
            definition,
            window: requested.window,
            resources: requested.resources.to_vec(),
            has_sandbox,
            managed,
        })
        .await
        .map_err(|e| match e {
            PlanSampleError::BadRequest(m) => {
                RunRequestError::BadRequest(format!("{target_ref}: {m}"))
            }
            PlanSampleError::Refused(refusal) => RunRequestError::Sample(refusal),
            PlanSampleError::Internal(m) => RunRequestError::Internal(m),
        })?;
    Ok(SampleOptions::from(planned))
}

impl From<PlannedSample> for SampleOptions {
    fn from(planned: PlannedSample) -> Self {
        Self {
            pipeline_name: planned.pipeline_name,
            dataset_name: planned.dataset_name,
            window: planned.window,
            resources: planned.resources,
            wall_clock_capped: planned.wall_clock_capped,
        }
    }
}

/// The branch's pipeline at `target_ref`: its compiled definition, and that
/// definition parsed.
async fn staged_pipeline(
    db: &DatabaseConnection,
    revision_id: Uuid,
    target_ref: &str,
) -> Result<(Value, AirwayPipelineSpec), RunRequestError> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT definition FROM airway_pipelines WHERE revision_id = $1 AND file_path = $2",
            [revision_id.into(), target_ref.into()],
        ))
        .await?
        .ok_or_else(|| RunRequestError::RefNotInRevision(target_ref.to_string()))?;
    let definition: Value = row.try_get("", "definition")?;
    let spec: AirwayPipelineSpec = serde_json::from_value(definition.clone())
        .map_err(|e| RunRequestError::BadRequest(format!("{target_ref}: {e}")))?;
    spec.validate()
        .map_err(|e| RunRequestError::BadRequest(format!("{target_ref}: {e}")))?;
    Ok((definition, spec))
}

async fn has_sandbox(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    pipeline: &str,
) -> Result<bool, RunRequestError> {
    let found = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT 1 AS found FROM workspace_preview_sources \
             WHERE workspace_id = $1 AND pipeline_name = $2 AND environment = 'sandbox'",
            [workspace_id.into(), pipeline.into()],
        ))
        .await?;
    Ok(found.is_some())
}

/// `database` is an `airhouse_managed` database in the revision's config.
async fn is_managed_airhouse(
    db: &DatabaseConnection,
    revision_id: Uuid,
    database: &str,
) -> Result<bool, RunRequestError> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT EXISTS (SELECT 1 FROM workspace_compiled_configs c, \
                 jsonb_array_elements(c.databases) d \
               WHERE c.revision_id = $1 AND d->>'name' = $2 \
                 AND d->>'type' = 'airhouse_managed') AS managed",
            [revision_id.into(), database.into()],
        ))
        .await?;
    Ok(match row {
        Some(r) => r.try_get("", "managed")?,
        None => false,
    })
}
