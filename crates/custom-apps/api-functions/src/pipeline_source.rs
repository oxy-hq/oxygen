//! An app pipeline's source, as its page executor reaches it
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §3.2, §5.1,
//! §5.2 step 3).
//!
//! - [`resolve_pipeline`]: the pipeline as the build an environment serves
//!   declares it, and where its pages land.
//! - [`served_pipelines`]: every pipeline that build declares, for the
//!   status route.
//! - [`pull_page`]: one run of the source function under the `pipeline`
//!   trigger, which only a `"pipelineSource": true` function is admitted under
//!   (`custom_apps_functions::queued_admission`), called with
//!   [`request_body`]: the resource, its cursor, the page limits the host
//!   enforces, so the source can size the page, and the run's timeout, so it
//!   can stop paging before the host stops it. The run keeps no output and
//!   only a capped error (`persist_result = false`): its output is the page,
//!   org data that goes only to Airhouse (§10). Its log lines are not streamed
//!   to the run's event log either.
//!
//! - [`parse_page`]: the source's 2xx answer as a page, or as the source's
//!   own refusal (`{ error: { code, message } }`), which is not retried.
//!
//! The host's page executor (`oxy-server`'s `drivers::pipeline_tasks`) is the
//! one caller. An `app_function` task that names the `pipeline` trigger is
//! refused (`app_function_executor::read_task`).

use std::time::Duration;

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
    /// How long a run of the source function lasts before the host stops it:
    /// its `timeoutSeconds`, 300 s when it declares none, at most 300 s
    /// (`custom_apps_functions::resolve_timeout`).
    pub source_timeout: Duration,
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
    let (app, environment, build) = served_build(db, app_id, env).await?;
    let build_id = build.id;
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
    let source_timeout =
        crate::custom_apps_functions::queued_run_timeout(db, app.id, build_id, &source_function)
            .await
            .map_err(transient("source function"))?;
    Ok(ResolvedPipeline {
        workspace_id: app.project_id,
        app_slug: app.slug,
        environment,
        spec,
        source_function,
        source_timeout,
    })
}

/// The app, the environment and the build it serves.
async fn served_build(
    db: &DatabaseConnection,
    app_id: Uuid,
    env: &str,
) -> Result<(apps::Model, AppEnvironment, app_builds::Model), ResolveError> {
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
    Ok((app, environment, build))
}

/// Every pipeline the build an environment serves declares, as a status read
/// lists them.
#[derive(Debug, Clone)]
pub struct ServedPipelines {
    /// The app's workspace (`apps.project_id`): its state rows and runs.
    pub workspace_id: Uuid,
    /// By name. A pipeline this release cannot read is `Err` with the reason,
    /// so a status read still names it.
    pub pipelines: std::collections::BTreeMap<String, Result<PipelineSpec, String>>,
}

/// The pipelines of app `app_id` in environment `env`, from the build the
/// environment serves. An environment that serves no build is `Gone`.
pub async fn served_pipelines(
    db: &DatabaseConnection,
    app_id: Uuid,
    env: &str,
) -> Result<ServedPipelines, ResolveError> {
    let (app, _, build) = served_build(db, app_id, env).await?;
    let manifest = build.manifest_json.as_ref();
    let names: Vec<String> = manifest
        .and_then(|m| m.get("pipelines"))
        .and_then(|block| block.as_object())
        .map(|block| block.keys().cloned().collect())
        .unwrap_or_default();
    let pipelines = names
        .into_iter()
        .filter_map(|name| match pipeline_from_manifest(manifest, &name) {
            Ok(Some(spec)) => Some((name, Ok(spec))),
            Ok(None) => None,
            Err(problem) => Some((name, Err(problem.message))),
        })
        .collect();
    Ok(ServedPipelines {
        workspace_id: app.project_id,
        pipelines,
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

/// The source's 2xx answer: a page, and an `error` that refuses it when it
/// is not `null` ([`parse_page`]).
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SourceAnswer {
    records: Vec<serde_json::Value>,
    #[serde(default)]
    cursor: serde_json::Value,
    has_more: bool,
    /// `null` reads as absent.
    #[serde(default)]
    error: Option<serde_json::Value>,
}

/// The `error` of an answer that is not a page; every other field skipped.
#[derive(Debug, serde::Deserialize)]
struct ErrorOnly {
    #[serde(default)]
    error: Option<serde_json::Value>,
}

/// Why a pull gave no page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullFailure {
    /// `source_refused` (not admitted), `source_failed` (it threw, timed
    /// out, or answered outside 2xx), `source_refused_page` (it answered 2xx
    /// with `error: { code, message }`: the message is `<code>: <message>`)
    /// or `source_page_invalid` (its answer is not a page, or its `error` is
    /// not that shape).
    pub code: &'static str,
    pub message: String,
    /// The page task retries it: a failed run, or a refusal that may be
    /// transient. An answer that is not a page is the source's bug, and a
    /// source's own refusal says the same cursor would fail again.
    pub retryable: bool,
}

/// The code a source's own refusal fails the page with (§11.8).
pub const SOURCE_REFUSED_PAGE: &str = "source_refused_page";

/// The longest code a source's refusal keeps.
const MAX_SOURCE_CODE_CHARS: usize = 64;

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
    /// The run's timeout ([`ResolvedPipeline::source_timeout`]). The request
    /// carries it so the source stops paging before the host stops it.
    pub timeout: Duration,
}

/// What a source is called with: `{ resource, cursor, limits, timeoutSeconds }`
/// (§5.1).
///
/// `timeoutSeconds` is the run's timeout, counted from when the function
/// starts, not an instant: the host builds this body before the run is
/// admitted, prepared and given an isolate slot (which can queue), and the
/// clock starts only once the isolate does. A deadline computed here would
/// fall early by however long that took; the source's own clock at entry
/// plus `timeoutSeconds` is the instant to within the isolate's start-up.
pub fn request_body(
    resource: &str,
    cursor: Option<&serde_json::Value>,
    limits: PageLimits,
    timeout: Duration,
) -> serde_json::Value {
    serde_json::json!({
        "resource": resource,
        "cursor": cursor,
        "limits": limits,
        "timeoutSeconds": timeout.as_secs(),
    })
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
        timeout,
    } = source;
    let body = request_body(resource, cursor, limits, timeout);
    let input = serde_json::to_vec(&body).unwrap_or_default();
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

/// The source's 2xx answer as a page, or as its own refusal.
///
/// - An `error` that is not `null` wins, beside a valid page or not: the
///   source said this page failed, so nothing it returned is loaded and the
///   cursor does not move. `{ code: string, message: string }` fails the page
///   as [`SOURCE_REFUSED_PAGE`] with `<code>: <message>`; any other `error`
///   as `source_page_invalid`. Neither is retried.
/// - Otherwise the answer must be `{ records: [...], cursor, hasMore }`, or
///   the page fails as `source_page_invalid`.
pub fn parse_page(body: &str) -> Result<SourcePage, PullFailure> {
    match serde_json::from_str::<SourceAnswer>(body) {
        Ok(SourceAnswer {
            error: Some(error), ..
        }) => Err(refusal(&error)),
        Ok(SourceAnswer {
            records,
            cursor,
            has_more,
            error: None,
        }) => Ok(SourcePage {
            records,
            cursor,
            has_more,
        }),
        Err(e) => match serde_json::from_str::<ErrorOnly>(body) {
            Ok(ErrorOnly { error: Some(error) }) => Err(refusal(&error)),
            _ => Err(PullFailure {
                code: "source_page_invalid",
                message: format!(
                    "the source must return {{ records: [...], cursor, hasMore }}; its answer \
                     does not parse: {}",
                    capped(&source_message(&e.to_string()))
                ),
                retryable: false,
            }),
        },
    }
}

/// A source's `error` as the page's failure ([`parse_page`]).
fn refusal(error: &serde_json::Value) -> PullFailure {
    let field = |key| error.get(key).and_then(serde_json::Value::as_str);
    let code = field("code").map(source_code).unwrap_or_default();
    match field("message") {
        Some(message) if !code.is_empty() => PullFailure {
            code: SOURCE_REFUSED_PAGE,
            message: capped(&format!("{code}: {}", source_message(message))),
            retryable: false,
        },
        _ => PullFailure {
            code: "source_page_invalid",
            message: "the source answered with an error that is not \
                      { code: string, message: string }"
                .to_string(),
            retryable: false,
        },
    }
}

/// A source's error code as the run record keeps it: letters, digits, `_`,
/// `-` and `.`, each other character as `_`, at most 64.
fn source_code(code: &str) -> String {
    code.trim()
        .chars()
        .take(MAX_SOURCE_CODE_CHARS)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// A source's error message as the run record keeps it: one line, without
/// the retry marker. The page task retries a failure whose text contains
/// `PIPELINE_RETRY_MARKER` anywhere, so a message that quoted it would turn
/// the refusal into a retry.
fn source_message(message: &str) -> String {
    use agentic_core::pipeline_task::PIPELINE_RETRY_MARKER;
    let mut line: String = message
        .chars()
        .take(MAX_ERROR_CHARS * 2)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    while line.contains(PIPELINE_RETRY_MARKER) {
        line = line.replace(PIPELINE_RETRY_MARKER, "");
    }
    line.trim().to_string()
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
    fn a_source_error_is_a_refusal_with_its_code_and_message_not_retried() {
        let err = parse_page(r#"{"error":{"code":"auth_revoked","message":"token revoked"}}"#)
            .unwrap_err();
        assert_eq!(err.code, SOURCE_REFUSED_PAGE);
        assert_eq!(err.message, "auth_revoked: token revoked");
        assert!(!err.retryable);
    }

    #[test]
    fn the_sdk_workaround_body_lands_as_the_refusal() {
        // `definePipelineSource` (#5591) puts the message in `records` too,
        // so a host without the refusal still quoted it.
        let err = parse_page(
            r#"{"records":"resource_unknown: no resource `x`","hasMore":false,
                "error":{"code":"resource_unknown","message":"no resource `x`"}}"#,
        )
        .unwrap_err();
        assert_eq!(err.code, SOURCE_REFUSED_PAGE);
        assert_eq!(err.message, "resource_unknown: no resource `x`");
        assert!(!err.retryable);
    }

    #[test]
    fn an_error_beside_a_valid_page_wins() {
        let err = parse_page(
            r#"{"records":[{"id":1}],"cursor":{"at":1},"hasMore":true,
                "error":{"code":"partial","message":"upstream cut the page short"}}"#,
        )
        .unwrap_err();
        assert_eq!(err.code, SOURCE_REFUSED_PAGE);
        assert_eq!(err.message, "partial: upstream cut the page short");
        // `error: null` is no error.
        let page = parse_page(r#"{"records":[],"hasMore":false,"error":null}"#).unwrap();
        assert!(!page.has_more);
    }

    #[test]
    fn a_malformed_error_is_an_invalid_page_not_retried() {
        for body in [
            r#"{"error":"nope"}"#,
            r#"{"error":{"code":"x"}}"#,
            r#"{"error":{"message":"no code"}}"#,
            r#"{"error":{"code":7,"message":"m"}}"#,
            r#"{"error":{"code":"  ","message":"m"}}"#,
            r#"{"records":[],"hasMore":false,"error":{"code":"x","message":1}}"#,
        ] {
            let err = parse_page(body).unwrap_err();
            assert_eq!(err.code, "source_page_invalid", "{body}");
            assert!(!err.retryable, "{body}");
        }
    }

    #[test]
    fn a_refusal_is_sanitised_and_capped_for_the_run_record() {
        use agentic_core::pipeline_task::PIPELINE_RETRY_MARKER;

        let body = serde_json::json!({
            "error": {
                "code": "bad code/with spaces",
                "message": format!(
                    "line one\nline two {PIPELINE_RETRY_MARKER} [pipeline:{PIPELINE_RETRY_MARKER}retry] {}",
                    "y".repeat(1000)
                ),
            }
        })
        .to_string();
        let err = parse_page(&body).unwrap_err();
        assert_eq!(err.code, SOURCE_REFUSED_PAGE);
        assert!(
            err.message
                .starts_with("bad_code_with_spaces: line one line two")
        );
        assert!(
            !err.message.contains(PIPELINE_RETRY_MARKER),
            "{}",
            err.message
        );
        assert!(!err.message.contains('\n'));
        assert_eq!(err.message.chars().count(), MAX_ERROR_CHARS);
        let long_code = format!(
            r#"{{"error":{{"code":"{}","message":"m"}}}}"#,
            "c".repeat(200)
        );
        let err = parse_page(&long_code).unwrap_err();
        assert_eq!(
            err.message,
            format!("{}: m", "c".repeat(MAX_SOURCE_CODE_CHARS))
        );
    }

    #[test]
    fn the_request_carries_resource_cursor_and_the_enforced_limits() {
        use agentic_core::pipeline_manifest::{DEFAULT_LIMITS, LimitsSpec};

        assert_eq!(
            request_body("issues", None, DEFAULT_LIMITS, Duration::from_secs(300)),
            serde_json::json!({
                "resource": "issues",
                "cursor": null,
                "limits": { "recordsPerPage": 5000, "pageBytes": 8388608, "cursorBytes": 4096 },
                "timeoutSeconds": 300,
            })
        );
        // A manifest override wins; what it leaves out stays at the default.
        let raised = LimitsSpec {
            records_per_page: Some(20_000),
            ..LimitsSpec::default()
        }
        .resolve();
        assert_eq!(
            request_body(
                "issues",
                Some(&serde_json::json!({"since": "x"})),
                raised,
                Duration::from_secs(60),
            ),
            serde_json::json!({
                "resource": "issues",
                "cursor": { "since": "x" },
                "limits": { "recordsPerPage": 20000, "pageBytes": 8388608, "cursorBytes": 4096 },
                "timeoutSeconds": 60,
            })
        );
    }

    #[test]
    fn an_error_is_capped_for_the_run_record() {
        assert_eq!(capped(&"x".repeat(1000)).chars().count(), MAX_ERROR_CHARS);
    }
}
