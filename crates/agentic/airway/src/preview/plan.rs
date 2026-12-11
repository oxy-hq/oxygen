//! A sample's plan at submit: the host half of [`SamplePolicy`], moved from
//! `oxy-api-previews`' `sample::validate` (domain backlog PV-C).
//!
//! The branch's pipeline is the host's to read from the staging revision; this
//! module counts its resources with a connector built offline (placeholder
//! credentials, as the change check does: nothing is called), reads
//! production's stored schema, and answers what the sample runs or why not.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

use super::{
    RequestedWindow, SampleAsk, SamplePolicy, SampleRefusal, SampleWindow, metadata_in_main,
};
use crate::config::{AirwayPipelineSpec, DestinationSpec};
use crate::schema_compat::Schema;
use crate::schema_compat::change::offline_connector;

/// What a sample request asks for.
pub struct Asked<'a> {
    pub window: Option<RequestedWindow>,
    pub resources: &'a [String],
    /// A sandbox company is registered for the pipeline.
    pub has_sandbox: bool,
}

/// What an accepted sample runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedSample {
    /// The pipeline's own name (its YAML `name:`), which production's rows
    /// are keyed by and its sandbox source is registered under.
    pub pipeline_name: String,
    /// The live dataset the destination writes; its preview schema is where
    /// the sample lands. `None` for an inline (memory) destination.
    pub dataset_name: Option<String>,
    pub window: Option<SampleWindow>,
    pub resources: Vec<String>,
    /// No window bounds it: the wall-clock cap does.
    pub wall_clock_capped: bool,
}

/// Why a sample could not be planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// The rules refuse it.
    Refused(SampleRefusal),
    /// Production's stored schema could not be read.
    Internal(String),
}

/// The plan for a sample of `spec` in `workspace_id`: the rules ([`plan`])
/// over production's stored schema, then no destination but the workspace's
/// managed Airhouse (`managed`, the host's to know).
pub async fn plan_sample(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    spec: &AirwayPipelineSpec,
    asked: &Asked<'_>,
    managed: bool,
) -> Result<PlannedSample, PlanError> {
    let stored = stored_schema(db, workspace_id, &spec.name)
        .await
        .map_err(PlanError::Internal)?;
    let planned = plan(spec, asked, stored.as_ref(), Utc::now()).map_err(PlanError::Refused)?;
    if !managed {
        let database = spec.destination.database_ref().unwrap_or_default();
        return Err(PlanError::Refused(SampleRefusal::NotManagedAirhouse {
            database: database.to_string(),
        }));
    }
    Ok(planned)
}

/// The pure rules, over a parsed spec and production's stored schema (`None`
/// when it never loaded): `SamplePolicy` with the resources the source
/// advertises; then no table whose load writes airway's metadata into `main`
/// (`metadata_in_main`, `422 sample_unsupported`); and no inline destination
/// but the test `memory` one.
pub fn plan(
    spec: &AirwayPipelineSpec,
    asked: &Asked<'_>,
    stored: Option<&Schema>,
    now: DateTime<Utc>,
) -> Result<PlannedSample, SampleRefusal> {
    let infos = offline_connector(spec).ok().map(|c| c.resources());
    let advertised = if spec.resources.is_empty() {
        infos
            .as_ref()
            .map(|i| i.iter().map(|r| r.name.clone()).collect())
    } else {
        Some(spec.resources.clone())
    };
    let plan = SamplePolicy::check(&SampleAsk {
        pipeline: &spec.name,
        kind: &spec.source.kind,
        window: asked.window,
        resources: asked.resources,
        advertised: advertised.as_deref(),
        has_sandbox: asked.has_sandbox,
        now,
    })?;
    let sampled = if plan.resources.is_empty() {
        &spec.resources
    } else {
        &plan.resources
    };
    let tables = metadata_in_main(infos.as_deref().unwrap_or_default(), stored, sampled);
    if !tables.is_empty() {
        return Err(SampleRefusal::Unsupported { tables });
    }
    let dataset_name = match &spec.destination {
        DestinationSpec::Reference(reference) => Some(reference.dataset_name.clone()),
        DestinationSpec::Inline(inline) if inline.kind == "memory" => None,
        DestinationSpec::Inline(inline) => {
            return Err(SampleRefusal::InlineDestination {
                kind: inline.kind.clone(),
            });
        }
    };
    Ok(PlannedSample {
        pipeline_name: spec.name.clone(),
        dataset_name,
        window: plan.window,
        resources: plan.resources,
        wall_clock_capped: plan.wall_clock_capped,
    })
}

/// `airway_workspace_pipeline_state.schema_json` for `(workspace, name)`; a
/// stored schema that does not parse is an error. (Out of `oxy-api-previews`'
/// `sample::record`.)
pub async fn stored_schema(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    name: &str,
) -> Result<Option<Schema>, String> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT schema_json FROM airway_workspace_pipeline_state \
             WHERE workspace_id = $1 AND pipeline_name = $2",
            [workspace_id.into(), name.into()],
        ))
        .await
        .map_err(|e| format!("reading the stored schema of {name}: {e}"))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let json: Option<serde_json::Value> = row
        .try_get("", "schema_json")
        .map_err(|e| format!("reading the stored schema of {name}: {e}"))?;
    json.map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("the stored schema of {name} does not parse: {e}"))
}
