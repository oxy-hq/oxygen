//! An app pipeline's source, as its page executor reaches it
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §3.2, §5.1,
//! §5.2 step 3).
//!
//! - [`resolve_pipeline`]: the pipeline as the build an environment serves
//!   declares it, and where its pages land.
//! - [`pull_page`]: one run of the source function under the `pipeline`
//!   trigger, which only a `"pipelineSource": true` function is admitted under
//!   (`custom_apps_functions::queued_admission`), called with
//!   [`request_body`]: the resource, its cursor and the page limits the host
//!   enforces, so the source can size the page. The run keeps no output and
//!   only a capped error (`persist_result = false`): its output is the page,
//!   org data that goes only to Airhouse (§10). Its log lines are not streamed
//!   to the run's event log either.
//!
//! The host's page executor (`oxy-server`'s `drivers::pipeline_tasks`) is the
//! one caller. An `app_function` task that names the `pipeline` trigger is
//! refused (`app_function_executor::read_task`).

use agentic_core::pipeline_manifest::{PageLimits, PipelineSpec, pipeline_from_manifest};
use entity::{app_builds, apps};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use oxy_custom_apps::env_resolve::resolve_function_environment;

use crate::custom_apps_functions::QueuedBy;
use crate::custom_apps_functions::queued_admission::QueuedTrigger;
use crate::custom_apps_functions::run_hosts::Hosts;

/// A pipeline, as an environment's build declares it.
#[derive(Debug, Clone)]
pub struct ResolvedPipeline {
    /// The app's workspace (`apps.project_id`): its state rows and runs.
    pub workspace_id: Uuid,
    pub app_slug: String,
    pub environment: AppEnvironment,
    pub spec: PipelineSpec,
    /// The source function's name.
    pub source_function: String,
}

/// Why a page has no pipeline to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    /// The app, the environment's build or the pipeline is gone: the run
    /// cannot go on.
    Gone(String),
    /// A lookup failed: the page is retried.
    Transient(String),
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gone(why) | Self::Transient(why) => f.write_str(why),
        }
    }
}

fn transient(what: &str) -> impl FnOnce(sea_orm::DbErr) -> ResolveError + '_ {
    move |e| ResolveError::Transient(format!("{what} lookup failed: {e}"))
}

/// `pipeline` of app `app_id` in environment `env`, from the build the
/// environment serves.
pub async fn resolve_pipeline(
    db: &DatabaseConnection,
    app_id: Uuid,
    env: &str,
    pipeline: &str,
) -> Result<ResolvedPipeline, ResolveError> {
    let gone = ResolveError::Gone;
    let environment = AppEnvironment::parse(env)
        .ok_or_else(|| gone(format!("the page names unknown environment {env:?}")))?;
    let app = apps::Entity::find_by_id(app_id)
        .one(db)
        .await
        .map_err(transient("app"))?
        .ok_or_else(|| gone(format!("app {app_id} not found")))?;
    let resolved = resolve_function_environment(db, &app, &environment)
        .await
        .map_err(transient("environment"))?;
    let build_id = resolved
        .build_id
        .ok_or_else(|| gone(format!("the {env} environment serves no build")))?;
    let build = app_builds::Entity::find_by_id(build_id)
        .one(db)
        .await
        .map_err(transient("build"))?
        .ok_or_else(|| gone(format!("build {build_id} not found")))?;
    // A pipeline this release cannot read (a newer release's disposition) is
    // gone for this release too, with the reason kept on the run.
    let spec = pipeline_from_manifest(build.manifest_json.as_ref(), pipeline)
        .map_err(|problem| {
            gone(format!(
                "the build the {env} environment serves declares pipeline {pipeline:?}, \
                 which this release cannot read: {}",
                problem.message
            ))
        })?
        .ok_or_else(|| {
            gone(format!(
                "the build the {env} environment serves declares no pipeline {pipeline:?}"
            ))
        })?;
    let source_function = spec
        .source_function()
        .ok_or_else(|| {
            gone(format!(
                "pipeline {pipeline:?} has a built-in source, which this release does not run"
            ))
        })?
        .to_string();
    Ok(ResolvedPipeline {
        workspace_id: app.project_id,
        app_slug: app.slug,
        environment,
        spec,
        source_function,
    })
}

/// What a source returned for one page: `{ records, cursor, hasMore }`
/// (§5.1).
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcePage {
    pub records: Vec<serde_json::Value>,
    #[serde(default)]
    pub cursor: serde_json::Value,
    pub has_more: bool,
}

/// Why a pull gave no page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullFailure {
    /// `source_refused` (not admitted), `source_failed` (it threw, timed
    /// out, or answered outside 2xx) or `source_page_invalid` (its answer is
    /// not a page).
    pub code: &'static str,
    pub message: String,
    /// The page task retries it: a failed run, or a refusal that may be
    /// transient. An answer that is not a page is the source's bug.
    pub retryable: bool,
}

/// The longest source error a pull hands on: the run record keeps 300
/// characters (§10).
const MAX_ERROR_CHARS: usize = 300;

fn capped(text: &str) -> String {
    text.chars().take(MAX_ERROR_CHARS).collect()
}

/// Which source function a pull runs, and where.
#[derive(Debug, Clone, Copy)]
pub struct SourceFunction<'a> {
    pub app_id: Uuid,
    pub environment: &'a AppEnvironment,
    pub function: &'a str,
    /// The limits the host enforces on the page (`PipelineSpec::limits`,
    /// which `agentic_airway::pages::limits::check_page` is given). The
    /// request carries them so the source can size the page (§5.1).
    pub limits: PageLimits,
}

/// What a source is called with: `{ resource, cursor, limits }` (§5.1).
pub fn request_body(
    resource: &str,
    cursor: Option<&serde_json::Value>,
    limits: PageLimits,
) -> serde_json::Value {
    serde_json::json!({ "resource": resource, "cursor": cursor, "limits": limits })
}

/// Run `source` once for a page of `resource` from `cursor` (module docs).
pub async fn pull_page(
    (db, hosts): (&DatabaseConnection, Hosts),
    source: SourceFunction<'_>,
    (resource, cursor): (&str, Option<&serde_json::Value>),
    cancel: tokio_util::sync::CancellationToken,
) -> Result<SourcePage, PullFailure> {
    let SourceFunction {
        app_id,
        environment,
        function,
        limits,
    } = source;
    let input = serde_json::to_vec(&request_body(resource, cursor, limits)).unwrap_or_default();
    let queued = QueuedBy {
        mode: "pipeline",
        trigger: QueuedTrigger::Pipeline,
        credential_token_id: None,
        task: None,
    };
    let report = crate::custom_apps_functions::run_scheduled_function(
        db,
        app_id,
        environment,
        function,
        queued,
        None,
        input,
        cancel,
        None,
        hosts,
    )
    .await
    .map_err(|refused| PullFailure {
        code: "source_refused",
        message: capped(&refused),
        retryable: true,
    })?;
    if report.status != "success" || !(200..300).contains(&report.http_status) {
        let why = report.error.unwrap_or_else(|| {
            format!(
                "the source answered {} ({})",
                report.http_status, report.status
            )
        });
        return Err(PullFailure {
            code: "source_failed",
            message: capped(&why),
            retryable: true,
        });
    }
    parse_page(&report.body)
}

/// The source's answer as a page.
pub fn parse_page(body: &str) -> Result<SourcePage, PullFailure> {
    serde_json::from_str(body).map_err(|e| PullFailure {
        code: "source_page_invalid",
        message: format!(
            "the source must return {{ records: [...], cursor, hasMore }}; its answer does not \
             parse: {}",
            capped(&e.to_string())
        ),
        retryable: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_reads_records_cursor_and_has_more() {
        let page =
            parse_page(r#"{"records":[{"id":1}],"cursor":{"since":"x"},"hasMore":true}"#).unwrap();
        assert_eq!(page.records.len(), 1);
        assert_eq!(page.cursor, serde_json::json!({"since": "x"}));
        assert!(page.has_more);
        let no_cursor = parse_page(r#"{"records":[],"hasMore":false}"#).unwrap();
        assert!(no_cursor.cursor.is_null());
    }

    #[test]
    fn an_answer_that_is_not_a_page_is_refused_not_retried() {
        for body in [
            "",
            "[]",
            r#"{"records":[]}"#,
            r#"{"records":{},"hasMore":false}"#,
        ] {
            let err = parse_page(body).unwrap_err();
            assert_eq!(err.code, "source_page_invalid", "{body}");
            assert!(!err.retryable);
        }
    }

    #[test]
    fn the_request_carries_resource_cursor_and_the_enforced_limits() {
        use agentic_core::pipeline_manifest::{DEFAULT_LIMITS, LimitsSpec};

        assert_eq!(
            request_body("issues", None, DEFAULT_LIMITS),
            serde_json::json!({
                "resource": "issues",
                "cursor": null,
                "limits": { "recordsPerPage": 5000, "pageBytes": 8388608, "cursorBytes": 4096 },
            })
        );
        // A manifest override wins; what it leaves out stays at the default.
        let raised = LimitsSpec {
            records_per_page: Some(20_000),
            ..LimitsSpec::default()
        }
        .resolve();
        assert_eq!(
            request_body("issues", Some(&serde_json::json!({"since": "x"})), raised),
            serde_json::json!({
                "resource": "issues",
                "cursor": { "since": "x" },
                "limits": { "recordsPerPage": 20000, "pageBytes": 8388608, "cursorBytes": 4096 },
            })
        );
    }

    #[test]
    fn an_error_is_capped_for_the_run_record() {
        assert_eq!(capped(&"x".repeat(1000)).chars().count(), MAX_ERROR_CHARS);
    }
}
