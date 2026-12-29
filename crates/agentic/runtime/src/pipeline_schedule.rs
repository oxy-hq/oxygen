//! An app pipeline's cron row, and how a fire of it starts a run
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §5.4).
//!
//! A `pipeline` row of `agentic_schedules` names its pipeline in
//! `target_ref`: `<app_id>/<pipeline>` in production, as a `function` row
//! does, and `<app_id>/<environment>/<pipeline>` elsewhere. Its `variables`
//! carry what the fire needs without reading the build: the source function
//! and the resources in the order a run walks them ([`FireVariables`]). The
//! host writes the rows (`custom_apps_env_schedules::reconcile`) from the
//! build each environment serves, and rewrites them at every publish.
//!
//! **A fire is a run, or nothing.** It creates the pipeline's incremental run
//! and queues its first page, or a live run absorbs it
//! (`pipeline_run_store::start_incremental_run`): a cron that outruns its
//! pipeline leaves one run going, never a queue of them, stalled or not. A
//! stalled run is the sweeper's (`pipeline_control_store::stalled_runs`): it
//! queues the next page once, and fails the run if it stalls again.

use agentic_core::task_queue::TaskQueue;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use uuid::Uuid;

use crate::entity::schedule;
use crate::pipeline_run_store::{NewRun, RunStart, start_incremental_run};

/// The `target_kind` of a pipeline's cron row.
pub const PIPELINE_TARGET_KIND: &str = "pipeline";

/// Where a `pipeline` schedule row points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineScheduleRef<'a> {
    pub app_id: &'a str,
    /// The `app_environments.name`; `None` is production.
    pub environment: Option<&'a str>,
    pub pipeline: &'a str,
}

impl<'a> PipelineScheduleRef<'a> {
    /// `<app_id>/<pipeline>` or `<app_id>/<environment>/<pipeline>`; no
    /// segment may be empty.
    pub fn parse(target_ref: &'a str) -> Option<Self> {
        let segments: Vec<&str> = target_ref.split('/').collect();
        if segments.iter().any(|segment| segment.is_empty()) {
            return None;
        }
        match segments[..] {
            [app_id, pipeline] => Some(Self {
                app_id,
                environment: None,
                pipeline,
            }),
            [app_id, environment, pipeline] => Some(Self {
                app_id,
                environment: Some(environment),
                pipeline,
            }),
            _ => None,
        }
    }

    pub fn target_ref(&self) -> String {
        match self.environment {
            None => format!("{}/{}", self.app_id, self.pipeline),
            Some(environment) => format!("{}/{environment}/{}", self.app_id, self.pipeline),
        }
    }

    /// The row's unique name: `pl:<target_ref>`, apart from a function's
    /// `fn:` names.
    pub fn schedule_name(&self) -> String {
        format!("pl:{}", self.target_ref())
    }

    /// The environment a page names: `production` for a two-segment ref.
    pub fn environment_name(&self) -> &'a str {
        self.environment.unwrap_or("production")
    }
}

/// What a pipeline row's `variables` carry for its fire.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FireVariables {
    pub source_function: String,
    /// The resources, in the order a run walks them.
    pub resources: Vec<String>,
}

/// What [`fire`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fire {
    /// A run was created and its first page queued; its id.
    Started(Uuid),
    /// A live run absorbed the fire; its id.
    Joined(Uuid),
}

/// Start a run for a fire of the `pipeline` row `s` (module docs). `trigger`
/// is the run's label: `scheduled` for the tick.
pub async fn fire(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    s: &schedule::Model,
    trigger: &str,
) -> Result<Fire, String> {
    let target = PipelineScheduleRef::parse(&s.target_ref).ok_or_else(|| {
        format!(
            "pipeline schedule target_ref must be '<app_id>/<pipeline>' or \
             '<app_id>/<environment>/<pipeline>', got {:?}",
            s.target_ref
        )
    })?;
    let app_id: Uuid = target.app_id.parse().map_err(|_| {
        format!(
            "pipeline schedule names app {:?}, not a uuid",
            target.app_id
        )
    })?;
    let vars: FireVariables = s
        .variables
        .clone()
        .ok_or_else(|| "pipeline schedule has no variables; publish the app again".to_string())
        .and_then(|v| {
            serde_json::from_value(v).map_err(|e| format!("pipeline schedule variables: {e}"))
        })?;
    let started = start_incremental_run(
        db,
        queue,
        NewRun {
            workspace_id: s.workspace_id,
            app_id,
            environment: target.environment_name(),
            pipeline: target.pipeline,
            trigger,
            resources: &vars.resources,
            source_function: &vars.source_function,
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(match started {
        RunStart::Created(id) => Fire::Started(id),
        RunStart::Coalesced(id) => Fire::Joined(id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ref_round_trips_in_production_and_an_environment() {
        let prod = PipelineScheduleRef::parse("a1/github").unwrap();
        assert_eq!(prod.environment, None);
        assert_eq!(prod.environment_name(), "production");
        assert_eq!(prod.target_ref(), "a1/github");
        assert_eq!(prod.schedule_name(), "pl:a1/github");
        let env = PipelineScheduleRef::parse("a1/dev-x/github").unwrap();
        assert_eq!(env.environment_name(), "dev-x");
        assert_eq!(env.target_ref(), "a1/dev-x/github");
        for bad in ["", "a1", "a1//github", "a1/b/c/d", "/github"] {
            assert!(PipelineScheduleRef::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn variables_read_back() {
        let vars = FireVariables {
            source_function: "pull-github".into(),
            resources: vec!["issues".into(), "pulls".into()],
        };
        let back: FireVariables =
            serde_json::from_value(serde_json::to_value(&vars).unwrap()).unwrap();
        assert_eq!(back, vars);
    }
}
